//! `dalo mcp status`: per harness and server, the desired, recorded and actual
//! state, the operation the next sync would run, the variables the
//! definition reads that the current shell lacks, and with `--auth` the
//! login state. Read-only: no lock, no writes, no `.hash-key`.
//!
//! - **Desired** comes from the shared resolution: `resolved`, `held` with
//!   its reason (also `pending_approval` and `risk_not_accepted` for a
//!   Git-source winner), `revoked` (selected, but its approval revoked; the
//!   next sync removes a normally managed entry, or disables a Codex
//!   user-scope local-policy entry while retaining its complete connection
//!   and machine-local approvals) or `not_selected`.
//! - **Operation** comes from the read-only plan of `sync::plan_location`, the
//!   one a dry-run sync makes (pending records settled in memory), not from
//!   a second classifier.
//! - **Missing variables** come from [`Definition::forwarded_env`] (stdio
//!   forwards, `bearer_env`, `header_env` and `client_secret_env`). Only the
//!   current shell is checked; a set but empty variable counts as missing.
//!   The output always says that a harness launched from a GUI can see
//!   another environment.
//! - **Login state** (`--auth`) uses the adapters' login-state capability;
//!   for Claude Code that runs `claude mcp get`, which connects to the
//!   server, and the output warns about it.
//! - **Hashes** follow the inventory: `hash` only for a record dalo mcp wrote
//!   itself, every other hash as a keyed `display_hash`.
//! - **Permission rules** (Claude Code only): whether the owned `deny` and
//!   `ask` rules of the entry's server are still in the target's user
//!   `settings.json`, read once per location through the adapter's
//!   read-only check; a refused file is "cannot verify", never "missing".
//!   Not a blocking gap: the next operation does not change.
//! - **Errors** of a harness location are data; the command exits 0.

#[allow(
    dead_code,
    reason = "The compact API is consumed by core status integration"
)]
mod compact;
mod render;

pub use compact::{CompactMcpSummary, TeamMcpOffer, compact_summary, team_mcp_offers};

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::mcp::adapter::{self, Adapter, LoginState, Scope, VarLookup};
use crate::mcp::config::Harness;
use crate::mcp::definition::Definition;
use crate::mcp::error::Result;
use crate::mcp::inventory::StoreView;
use crate::mcp::output::Report;
use crate::mcp::resolver::Resolution;
use crate::mcp::source::load_resolution;
use crate::mcp::state::{RecordKey, RecordState};
use crate::mcp::store::{Environment, StorePaths};
use crate::mcp::suggest::{did_you_mean, suggest};
use crate::mcp::sync::{
    Desired, HeldReason, LocationPlan, Operation, PlanStatus, PlannedEntry, desired_for,
    plan_location,
};
use crate::process::ProcessRunner;

/// The caveat every `status` output carries.
pub const ENVIRONMENT_CAVEAT: &str = "variables are checked in this shell only; a harness launched from a GUI (a desktop app, a dock or a launcher) can see a different environment";

/// The warning of `status --auth` and `doctor --auth`.
pub const AUTH_WARNING: &str = "--auth runs `claude mcp get` for every Claude Code entry that can use OAuth, which connects to that server";

/// What the resolver wants for a server in one harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesiredState {
    /// Selected for the harness and resolved to a definition.
    Resolved,
    /// Selected for the harness and held (see the reason).
    Held,
    /// Selected, but the approval of its Git-source winner was revoked; the
    /// next sync removes a normally managed entry or disables a Codex
    /// user-scope local-policy entry without claiming process termination.
    Revoked,
    /// Not selected for the harness (it has a record only).
    NotSelected,
}

impl DesiredState {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            DesiredState::Resolved => "resolved",
            DesiredState::Held => "held",
            DesiredState::Revoked => "revoked",
            DesiredState::NotSelected => "not_selected",
        }
    }
}

/// What the write state records for an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedState {
    /// dalo mcp owns the entry.
    Owned,
    /// A write of dalo mcp was interrupted; the next sync settles it.
    Pending,
    /// No record.
    None,
}

impl RecordedState {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            RecordedState::Owned => "owned",
            RecordedState::Pending => "pending",
            RecordedState::None => "none",
        }
    }
}

/// Whether the entry exists in the harness file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActualState {
    /// The entry exists.
    Present,
    /// The entry does not exist.
    Absent,
    /// The harness could not be read (or is not present).
    Unknown,
}

impl ActualState {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            ActualState::Present => "present",
            ActualState::Absent => "absent",
            ActualState::Unknown => "unknown",
        }
    }
}

/// The status of a harness location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationState {
    /// Read and planned.
    Read,
    /// Neither the harness file nor its binary exists.
    NotPresent,
    /// The location could not be resolved or read (see the error).
    Failed,
    /// The recorded file differs from the resolved one.
    LocationChanged,
    /// The entry root cannot be edited.
    Unsupported,
}

impl LocationState {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            LocationState::Read => "read",
            LocationState::NotPresent => "not_present",
            LocationState::Failed => "failed",
            LocationState::LocationChanged => "location_changed",
            LocationState::Unsupported => "unsupported",
        }
    }
}

/// An owned permission rule that is missing from the user settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingRule {
    /// The rule array: `deny` or `ask`.
    pub array: &'static str,
    /// The full rule, `mcp__<server>__<tool>`.
    pub rule: String,
}

/// Whether the owned `deny` and `ask` permission rules of a Claude Code
/// entry's server are in the target's user `settings.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionRules {
    /// Every one is present.
    Ok,
    /// These are missing, sorted by array and rule.
    Missing(Vec<MissingRule>),
    /// The file could not be verified; the stable reason code (such as
    /// `invalid_json`, `duplicate_key` or `location_changed`).
    CannotVerify(&'static str),
}

impl PermissionRules {
    /// The stable string form of the state.
    pub fn as_str(&self) -> &'static str {
        match self {
            PermissionRules::Ok => "ok",
            PermissionRules::Missing(_) => "missing",
            PermissionRules::CannotVerify(_) => "cannot_verify",
        }
    }

    /// Converts the adapter's check result.
    pub(crate) fn of(check: adapter::claude::RuleCheck) -> Self {
        match check {
            adapter::claude::RuleCheck::Present => PermissionRules::Ok,
            adapter::claude::RuleCheck::Missing(missing) => PermissionRules::Missing(
                missing
                    .into_iter()
                    .map(|(array, rule)| MissingRule {
                        array: array.key(),
                        rule,
                    })
                    .collect(),
            ),
            adapter::claude::RuleCheck::CannotVerify(reason) => {
                PermissionRules::CannotVerify(reason)
            }
        }
    }
}

/// The status of one server in one harness.
#[derive(Debug, Clone)]
pub struct EntryStatus {
    /// Codex ownership and the corresponding connection/native hash domain.
    pub policy_ownership: Option<crate::mcp::adapter::codex::ownership::PolicyOwnership>,
    /// Safe user-layer observation, never the globally effective policy.
    pub local_policy: Option<crate::mcp::redact::LocalPolicyObservation>,
    /// Security revocation prevents silent reactivation.
    pub revocation_blocked: bool,
    /// Actionable planner notices, including blocked ownership/lifecycle changes.
    pub management_notices: Vec<String>,
    /// The server (entry) name.
    pub name: String,
    /// What the resolver wants.
    pub desired: DesiredState,
    /// The hold reason, for `held`.
    pub reason: Option<HeldReason>,
    /// The source of the winning (or holding) definition.
    pub source: Option<String>,
    /// What the write state records.
    pub recorded: RecordedState,
    /// `<harness>:<scope>` of an adopted entry.
    pub adopted_from: Option<String>,
    /// How often a `vanished` re-add was promoted.
    pub vanish_count: u64,
    /// Whether the entry exists.
    pub actual: ActualState,
    /// The plain owned hash, for a record dalo mcp wrote itself.
    pub hash: Option<String>,
    /// The keyed display hash of every other hash.
    pub display_hash: Option<String>,
    /// The operation the next sync would run; `None` when the harness was
    /// not planned.
    pub operation: Option<Operation>,
    /// The variables the definition reads that are unset or empty here.
    pub missing_variables: Vec<String>,
    /// The login state, with `--auth`.
    pub login: Option<LoginState>,
    /// The owned `deny` and `ask` permission rules of the server; `None`
    /// for a Codex entry and when the target holds no such rule record.
    pub permission_rules: Option<PermissionRules>,
    /// The redacted credential binding of the server for this target
    /// (ADR 0015); never its `command` or `args`.
    pub credential_binding: Option<crate::mcp::binding::CredentialBindingView>,
}

/// The status of one harness location.
#[derive(Debug, Clone)]
pub struct HarnessStatus {
    /// The harness.
    pub harness: Harness,
    /// The scope.
    pub scope: Scope,
    /// The harness file, when it was resolved.
    pub file: Option<PathBuf>,
    /// The location status.
    pub state: LocationState,
    /// Why the location failed.
    pub error: Option<crate::mcp::error::Error>,
    /// Location-level notices.
    pub notices: Vec<String>,
    /// The entries, sorted by name.
    pub entries: Vec<EntryStatus>,
}

/// The whole status.
#[derive(Debug, Clone)]
pub struct Status {
    /// The store root.
    pub store: PathBuf,
    /// Whether the store is initialized.
    pub initialized: bool,
    /// Whether display hashes are shown.
    pub display_hashes: bool,
    /// Whether `--auth` was given.
    pub auth: bool,
    /// The harness locations, in adapter order.
    pub harnesses: Vec<HarnessStatus>,
    /// Every missing variable, sorted and deduplicated.
    pub missing_variables: Vec<String>,
    /// Command-level notices; the first is always [`ENVIRONMENT_CAVEAT`].
    pub notices: Vec<String>,
}

/// The options of `status`.
#[derive(Default)]
pub struct StatusOptions<'a> {
    /// The harnesses to show; empty means every adapter.
    pub harnesses: BTreeSet<Harness>,
    /// The servers to show; empty means every selected or recorded one.
    pub names: BTreeSet<String>,
    /// Query the login state.
    pub auth: bool,
    /// Looks up a variable of the current shell; `None` reads the process
    /// environment.
    pub var: Option<VarLookup<'a>>,
    /// The store flag and target of the commands the notices suggest.
    pub recovery: crate::mcp::next::Recovery,
}

/// The variables of a definition that are unset or empty in the shell.
pub(crate) fn missing_variables(definition: &Definition, var: VarLookup<'_>) -> Vec<String> {
    definition
        .forwarded_env()
        .into_iter()
        .filter(|name| var(name).is_none_or(|value| value.is_empty()))
        .collect()
}

struct Context<'a> {
    paths: &'a StorePaths,
    env: &'a Environment,
    bindings: crate::mcp::binding::BindingLookup<'a>,
    store: &'a StoreView,
    resolution: &'a Resolution,
    options: &'a StatusOptions<'a>,
    var: VarLookup<'a>,
}

fn location_status(context: &Context<'_>, adapter: &dyn Adapter, scope: Scope) -> HarnessStatus {
    let harness = adapter.harness();
    let desired = desired_for(adapter, context.resolution, context.bindings);
    let mut settled = context.store.state.clone();
    let plan = plan_location(
        adapter,
        context.env,
        scope,
        &mut settled,
        &desired,
        &context.options.names,
    );
    let mut status = HarnessStatus {
        harness,
        scope,
        file: None,
        state: LocationState::Read,
        error: None,
        notices: Vec::new(),
        entries: Vec::new(),
    };
    let (read, planned) = match plan {
        LocationPlan::Failed { location, error } => {
            status.file = location.map(|location| location.file);
            status.state = LocationState::Failed;
            status.error = Some(error);
            (None, Vec::new())
        }
        LocationPlan::NotPresent { location } => {
            status.file = Some(location.file);
            status.state = LocationState::NotPresent;
            status.notices.push("harness not present".to_owned());
            (None, Vec::new())
        }
        LocationPlan::Planned { read, planned, .. } => {
            status.file = Some(read.location.file.clone());
            status.state = match planned.status {
                PlanStatus::Ready => LocationState::Read,
                PlanStatus::LocationChanged => LocationState::LocationChanged,
                PlanStatus::UnsupportedRoot => {
                    status
                        .notices
                        .push(adapter.texts().unsupported_root.to_owned());
                    LocationState::Unsupported
                }
            };
            (Some(read), planned.entries)
        }
    };
    let in_scope =
        |name: &str| context.options.names.is_empty() || context.options.names.contains(name);
    let key = |name: &str| RecordKey {
        harness,
        scope,
        name: name.to_owned(),
    };
    let recorded: BTreeSet<&str> = context
        .store
        .state
        .records
        .keys()
        .filter(|record| record.harness == harness && record.scope == scope)
        .map(|record| record.name.as_str())
        .collect();
    // `desired_for` leaves a revoked server out, like an unselected one;
    // a selected one is still listed (as `revoked`), with or without a
    // record.
    let is_revoked = |server: &crate::mcp::resolver::ServerResolution| {
        server.status == crate::mcp::resolver::Status::Revoked && server.harnesses.contains(harness)
    };
    let revoked = context
        .resolution
        .servers
        .iter()
        .filter(|server| is_revoked(server))
        .map(|server| server.name.as_str());
    let names: BTreeSet<&str> = desired
        .keys()
        .map(String::as_str)
        .chain(recorded)
        .chain(revoked)
        .filter(|name| in_scope(name))
        .collect();
    let planned: BTreeMap<&str, &PlannedEntry> = planned
        .iter()
        .map(|entry| (entry.name.as_str(), entry))
        .collect();
    // The owned `deny` / `ask` rules of the target, by server; the settings
    // file is read only when an entry has some.
    let rules = if harness == Harness::Claude {
        crate::mcp::state::rule::verified_by_server(&context.store.state.rules)
    } else {
        BTreeMap::new()
    };
    let settings = adapter::claude::SettingsView::new(context.env);
    for name in names {
        let record = context.store.state.records.get(&key(name));
        let server = context
            .resolution
            .servers
            .iter()
            .find(|server| server.name == name);
        let (state, reason) = match desired.get(name) {
            Some(Desired::Render { .. }) => (DesiredState::Resolved, None),
            Some(Desired::Revoked) => (DesiredState::Revoked, None),
            Some(Desired::Held(reason)) => (DesiredState::Held, Some(*reason)),
            None if server.is_some_and(is_revoked) => (DesiredState::Revoked, None),
            None => (DesiredState::NotSelected, None),
        };
        let actual = read.as_ref().map(|read| read.entries.get(name));
        let local_hash = record
            .filter(|record| {
                record.meta.policy_ownership
                    == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
            })
            .and_then(|_| actual.flatten())
            .and_then(|entry| entry.value.as_ref())
            .and_then(|raw| crate::mcp::adapter::codex::ownership::connection_hash(raw.value()));
        let actual_hash = if record.is_some_and(|record| {
            record.meta.policy_ownership
                == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
        }) {
            local_hash.as_deref()
        } else {
            actual.flatten().map(|entry| entry.hash.as_str())
        };
        let (hash, display_hash) = context.store.shown_hashes(record, actual_hash);
        let missing = match (state, server.and_then(|server| server.definition.as_ref())) {
            (DesiredState::Resolved, Some(definition)) => {
                missing_variables(definition, context.var)
            }
            _ => Vec::new(),
        };
        let operation = match (planned.get(name), state) {
            (Some(entry), _) => Some(entry.operation),
            // The planner skips a held server dalo mcp does not own.
            (None, DesiredState::Held) if read.is_some() => Some(Operation::Held),
            (None, _) => None,
        };
        let credential_binding = context
            .bindings
            .get(name, harness)
            .map(crate::mcp::binding::Binding::view);
        let mut management_notices: Vec<String> = planned
            .get(name)
            .map(|entry| entry.gaps.iter().map(|gap| gap.reason.clone()).collect())
            .unwrap_or_default();
        if let Some(hint) = planned.get(name).and_then(|entry| {
            let target = context.bindings.target_id(harness);
            crate::mcp::binding::gap_hint(
                &entry.gaps,
                name,
                target,
                || {
                    context.bindings.get(name, harness).map_or(
                        crate::mcp::binding::RebindHelper::Explicit { args: 0 },
                        |binding| {
                            crate::mcp::binding::RebindHelper::for_binding(
                                crate::mcp::binding::capture::target_holds_bound_helper(
                                    context.paths,
                                    context.env,
                                    target,
                                    binding,
                                ),
                                binding,
                            )
                        },
                    )
                },
                &context.options.recovery,
            )
        }) {
            management_notices.push(hint);
        }
        if let Some(problem) = credential_binding.as_ref().and_then(|view| view.problem) {
            management_notices.push(format!(
                "the header helper of the credential binding cannot run here ({problem}); sync still writes it; run {}",
                context.options.recovery.hint("doctor")
            ));
        }
        status.entries.push(EntryStatus {
            credential_binding,
            policy_ownership: (harness == Harness::Codex).then(|| {
                record
                    .map(|record| record.meta.policy_ownership)
                    .or_else(|| desired_ownership(desired.get(name)))
                    .unwrap_or_default()
            }),
            local_policy: record
                .filter(|record| {
                    record.meta.policy_ownership
                        == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
                })
                .and_then(|_| actual.flatten())
                .and_then(|entry| entry.value.as_ref())
                .and_then(|raw| {
                    crate::mcp::redact::LocalPolicyObservation::of(raw.value(), "user")
                }),
            revocation_blocked: record.is_some_and(|record| record.meta.revocation_blocked),
            management_notices,
            name: name.to_owned(),
            desired: state,
            reason,
            source: server
                .filter(|_| state != DesiredState::NotSelected)
                .and_then(|server| server.source.clone()),
            recorded: match record.map(|record| &record.state) {
                Some(RecordState::Owned(_)) => RecordedState::Owned,
                Some(RecordState::Pending { .. }) => RecordedState::Pending,
                None => RecordedState::None,
            },
            adopted_from: record
                .and_then(|record| record.meta.adopted_from.as_ref())
                .map(crate::mcp::state::AdoptedFrom::label),
            vanish_count: record.map_or(0, |record| record.meta.vanish_count),
            actual: match actual {
                Some(Some(_)) => ActualState::Present,
                Some(None) => ActualState::Absent,
                None => ActualState::Unknown,
            },
            hash,
            display_hash,
            operation: {
                let permission_rules = rules.get(name).map(|keys| {
                    PermissionRules::of(settings.check(keys.iter().map(|key| key.as_check())))
                });
                if matches!(permission_rules, Some(PermissionRules::CannotVerify(_))) {
                    Some(Operation::Blocked)
                } else {
                    operation
                }
            },
            missing_variables: missing,
            login: None,
            permission_rules: rules.get(name).map(|keys| {
                PermissionRules::of(settings.check(keys.iter().map(|key| key.as_check())))
            }),
        });
    }
    if context.options.auth {
        if let Some(read) = &read {
            let present: Vec<String> = status
                .entries
                .iter()
                .filter(|entry| read.entries.contains_key(&entry.name))
                .map(|entry| entry.name.clone())
                .collect();
            let states = login_states(adapter, context.env, &present);
            for entry in &mut status.entries {
                entry.login = Some(
                    states
                        .get(&entry.name)
                        .copied()
                        .unwrap_or(LoginState::Unknown),
                );
            }
        } else {
            for entry in &mut status.entries {
                entry.login = Some(LoginState::Unknown);
            }
        }
    }
    status
}

fn desired_ownership(
    desired: Option<&Desired>,
) -> Option<crate::mcp::adapter::codex::ownership::PolicyOwnership> {
    match desired {
        Some(Desired::Render { rendered, .. }) => Some(if rendered.local_policy.is_some() {
            crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
        } else {
            crate::mcp::adapter::codex::ownership::PolicyOwnership::Managed
        }),
        _ => None,
    }
}

/// The login states of the named entries, through the adapter's
/// capability; no call without names.
pub(crate) fn login_states(
    adapter: &dyn Adapter,
    env: &Environment,
    names: &[String],
) -> BTreeMap<String, LoginState> {
    if names.is_empty() {
        return BTreeMap::new();
    }
    adapter.login_state(env, &ProcessRunner::default(), names)
}

/// Builds the status.
pub fn build(
    paths: &StorePaths,
    env: &Environment,
    options: &StatusOptions<'_>,
    warnings: &mut Vec<String>,
) -> Result<Status> {
    let store = StoreView::load(paths, warnings)?;
    let resolution = load_resolution(paths, &store.config, &store.approvals);
    Ok(build_from(
        paths,
        env,
        options,
        &store,
        &resolution,
        warnings,
    ))
}

/// Builds the status from a store view and a resolution the caller already
/// loaded, so `next` reads the store and the sources once.
pub(crate) fn build_from(
    paths: &StorePaths,
    env: &Environment,
    options: &StatusOptions<'_>,
    store: &StoreView,
    resolution: &Resolution,
    warnings: &mut Vec<String>,
) -> Status {
    let process_env = |name: &str| std::env::var_os(name);
    let var: VarLookup<'_> = options.var.unwrap_or(&process_env);
    let mut notices = vec![ENVIRONMENT_CAVEAT.to_owned()];
    for server in &resolution.servers {
        if (!options.names.is_empty() && !options.names.contains(&server.name))
            || (!options.harnesses.is_empty()
                && !options
                    .harnesses
                    .iter()
                    .any(|harness| server.harnesses.contains(*harness)))
        {
            continue;
        }
        let findings = server
            .definition
            .as_ref()
            .map(crate::mcp::audit::audit)
            .or_else(|| server.gated.as_ref().map(|gated| gated.findings.clone()))
            .unwrap_or_default();
        if findings
            .iter()
            .any(|finding| finding.rule == crate::mcp::audit::AuditRule::InsecureHttp)
        {
            notices.push(format!(
                "`{}`: {}",
                server.name,
                crate::mcp::audit::INSECURE_HTTP_WARNING
            ));
        }
    }
    if !store.initialized {
        notices.push(format!(
            "the store at {} is not initialized: nothing is selected or managed yet; run {}",
            paths.root.display(),
            options.recovery.untargeted().hint("init")
        ));
    }
    if options.auth {
        warnings.push(AUTH_WARNING.to_owned());
        notices.push(AUTH_WARNING.to_owned());
    }
    let context = Context {
        paths,
        env,
        bindings: crate::mcp::binding::BindingLookup::new(&store.bindings, paths),
        store,
        resolution,
        options,
        var,
    };
    let mut harnesses = Vec::new();
    for adapter in adapter::registry() {
        if !paths.accepts(adapter.harness()) {
            continue;
        }
        if !options.harnesses.is_empty() && !options.harnesses.contains(&adapter.harness()) {
            continue;
        }
        for scope in adapter.write_scopes() {
            harnesses.push(location_status(&context, *adapter, *scope));
        }
    }
    let shown: BTreeSet<&str> = harnesses
        .iter()
        .flat_map(|harness| harness.entries.iter().map(|entry| entry.name.as_str()))
        .collect();
    for name in &options.names {
        if !shown.contains(name.as_str()) {
            let selected = store.config.selections.iter().map(|s| s.server.as_str());
            let managed = store.state.records.keys().map(|key| key.name.as_str());
            let suggestions = suggest(name, selected.chain(managed));
            notices.push(format!(
                "`{name}` is neither selected nor managed{}",
                did_you_mean(&suggestions)
            ));
        }
    }
    let missing: BTreeSet<String> = harnesses
        .iter()
        .flat_map(|harness| harness.entries.iter())
        .flat_map(|entry| entry.missing_variables.iter().cloned())
        .collect();
    Status {
        store: paths.root.clone(),
        initialized: store.initialized,
        display_hashes: store.key.is_some(),
        auth: options.auth,
        harnesses,
        missing_variables: missing.into_iter().collect(),
        notices,
    }
}

/// Runs `status` and renders it.
pub fn status(
    paths: &StorePaths,
    env: &Environment,
    options: &StatusOptions<'_>,
    warnings: &mut Vec<String>,
) -> Result<Report> {
    let status = build(paths, env, options, warnings)?;
    Ok(Report::new(render::json(&status), render::text(&status)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::definition::parse_definition;
    use std::ffi::OsString;

    #[test]
    fn set_but_empty_variables_should_be_missing() {
        let definition = parse_definition(
            "name = \"a\"\n[transport]\ntype = \"stdio\"\ncommand = \"x\"\n\
             [env]\nA = { forward = true }\nB = { forward = true }\nC = { forward = true }\n",
            "a",
        )
        .unwrap();
        let lookup = |name: &str| match name {
            "A" => Some(OsString::from("set")),
            "B" => Some(OsString::new()),
            _ => None,
        };
        assert_eq!(missing_variables(&definition, &lookup), ["B", "C"]);

        assert_eq!(DesiredState::NotSelected.as_str(), "not_selected");
        assert_eq!(RecordedState::Pending.as_str(), "pending");
        assert_eq!(ActualState::Unknown.as_str(), "unknown");
        assert_eq!(LocationState::LocationChanged.as_str(), "location_changed");
        assert_eq!(LoginState::NeedsLogin.as_str(), "needs_login");
    }
}
