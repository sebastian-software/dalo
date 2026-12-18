//! `dalo mcp doctor`: health checks of the store, the harnesses and the
//! managed entries. Read-only: no lock, no writes, no `.hash-key`.
//!
//! Every check has a severity, `ok`, `warn` or `error`, a message, a hint
//! and `verified`: `true` or `false` on a `harness_version` check that read
//! a version (a newer patch release of the newest verified version is `ok`
//! with `verified: false`), `null` on every other check. `doctor` exits 1
//! when any check is `error` (`doctor-failed`, with the document as
//! `data`); `warn` keeps exit 0. A corrupt or uninitialized
//! store is reported as `error` checks instead of aborting, and the checks
//! that need the store are then left out.
//!
//! The checks, in output order: `store`, `state`, `hash_key`, `approvals`,
//! `harness_version` (per adapter, see `version`), `git`,
//! `discovery` (only when it fails), `harness_config`,
//! `drift`, `location_changed`, `pending`, `recurring_vanish`, `shadowing`,
//! `static_token`, `pending_approval`, `name_length`, `permission_rules`
//! (only when the store holds owned `deny` or `ask` rule records),
//! `credential_binding` (only when `bindings.toml` holds a binding for the
//! store view, see `bindings`; a corrupt file is an `error` check right
//! after `approvals`), `credential_names`, `managed_policy`, and with
//! `--auth` `login`. A check
//! without findings reports one `ok`. Messages name harnesses, scopes, files, entries and
//! variables only. A corrupt `approvals.toml` is an `error` check like a
//! corrupt `config.toml` (see `sources`), and `git` is never run.

mod bindings;
mod render;
mod sources;
mod version;

use crate::mcp::adapter::{self, Adapter, LoginState, Scope};
use crate::mcp::approval::Approvals;
use crate::mcp::config::{Config, Harness};
use crate::mcp::definition::{Auth, MAX_NAME_LEN, Transport};
use crate::mcp::error::{Error, Result};
use crate::mcp::hashkey;
use crate::mcp::inventory::{self, Class, Inventory, InventoryOptions};
use crate::mcp::next::Recovery;
use crate::mcp::output::Report;
use crate::mcp::resolver::{Resolution, Status};
use crate::mcp::source::load_resolution;
use crate::mcp::state::{self, OriginScope, State};
use crate::mcp::status::{AUTH_WARNING, login_states};
use crate::mcp::store::{Environment, StorePaths};
use crate::process::ProcessRunner;
use version::Probe;

/// How serious a check is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Nothing to do (also informational checks).
    Ok,
    /// Something to look at; `doctor` still exits 0.
    Warn,
    /// Something is broken; `doctor` exits 1.
    Error,
}

impl Severity {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Ok => "ok",
            Severity::Warn => "warn",
            Severity::Error => "error",
        }
    }
}

/// The kind of a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckId {
    /// `config.toml`: initialized, valid, supported schema version.
    Store,
    /// `state.toml`: valid, supported schema version.
    State,
    /// `.hash-key`: present and valid.
    HashKey,
    /// `approvals.toml`: valid, without orphaned approvals.
    Approvals,
    /// The harness CLI's presence and `--version`.
    HarnessVersion,
    /// `git` is on `PATH` when a Git source is registered.
    Git,
    /// Discovery (the inventory the harness checks build on) could run.
    Discovery,
    /// Every discovered harness file could be read.
    HarnessConfig,
    /// An owned entry was changed outside Dalo MCP.
    Drift,
    /// Records for another harness file.
    LocationChanged,
    /// An interrupted write.
    Pending,
    /// An owned entry vanished and was re-added at least twice.
    RecurringVanish,
    /// A narrower scope shadows a managed entry.
    Shadowing,
    /// A static token where the server supports OAuth.
    StaticToken,
    InsecureHttp,
    /// A selected server is held for approval.
    PendingApproval,
    /// An unmanaged entry name longer than the name limit.
    NameLength,
    /// An owned `deny` or `ask` permission rule is missing from, or cannot
    /// be verified in, the Claude Code user settings file.
    PermissionRules,
    /// `bindings.toml` and its credential bindings: a helper that cannot
    /// run or has unsafe permissions, an orphaned binding, an origin that
    /// changed (ADR 0015).
    CredentialBinding,
    /// The credential-name list can be incomplete (informational).
    CredentialNames,
    /// Managed-policy deny lists are invisible to dalo mcp (informational).
    ManagedPolicy,
    /// The login state of a managed entry (`--auth`).
    Login,
}

impl CheckId {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            CheckId::Store => "store",
            CheckId::State => "state",
            CheckId::HashKey => "hash_key",
            CheckId::Approvals => "approvals",
            CheckId::HarnessVersion => "harness_version",
            CheckId::Git => "git",
            CheckId::Discovery => "discovery",
            CheckId::HarnessConfig => "harness_config",
            CheckId::Drift => "drift",
            CheckId::LocationChanged => "location_changed",
            CheckId::Pending => "pending",
            CheckId::RecurringVanish => "recurring_vanish",
            CheckId::Shadowing => "shadowing",
            CheckId::StaticToken => "static_token",
            CheckId::InsecureHttp => "insecure_http",
            CheckId::PendingApproval => "pending_approval",
            CheckId::NameLength => "name_length",
            CheckId::PermissionRules => "permission_rules",
            CheckId::CredentialBinding => "credential_binding",
            CheckId::CredentialNames => "credential_names",
            CheckId::ManagedPolicy => "managed_policy",
            CheckId::Login => "login",
        }
    }
}

/// One check result.
#[derive(Debug, Clone)]
pub struct Check {
    /// The kind.
    pub check: CheckId,
    /// The severity.
    pub severity: Severity,
    /// The harness it is about.
    pub harness: Option<Harness>,
    /// The entry or server it is about.
    pub server: Option<String>,
    /// The error code behind it, if any.
    pub code: Option<&'static str>,
    /// What was found.
    pub message: String,
    /// What to do; `None` when nothing is to do.
    pub hint: Option<String>,
    /// For a `harness_version` check that read a version: whether it is one
    /// of the verified versions. `None` for every other check, so a newer,
    /// unverified patch release stays machine-readable while it is `ok`.
    pub verified: Option<bool>,
}

impl Check {
    fn new(check: CheckId, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            check,
            severity,
            harness: None,
            server: None,
            code: None,
            message: message.into(),
            hint: None,
            verified: None,
        }
    }

    fn ok(check: CheckId, message: impl Into<String>) -> Self {
        Self::new(check, Severity::Ok, message)
    }

    fn warn(check: CheckId, message: impl Into<String>) -> Self {
        Self::new(check, Severity::Warn, message)
    }

    fn error(check: CheckId, error: &Error) -> Self {
        let mut check = Self::new(check, Severity::Error, error.message());
        check.code = Some(error.reason());
        check
    }

    fn harness(mut self, harness: Harness) -> Self {
        self.harness = Some(harness);
        self
    }

    fn server(mut self, server: &str) -> Self {
        self.server = Some(server.to_owned());
        self
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self
    }

    fn verified(mut self, verified: bool) -> Self {
        self.verified = Some(verified);
        self
    }
}

/// The whole doctor report.
#[derive(Debug, Clone)]
pub struct Doctor {
    /// The store root.
    pub store: std::path::PathBuf,
    /// The current repository, when discovery ran.
    pub repository: Option<std::path::PathBuf>,
    /// Whether `--auth` was given.
    pub auth: bool,
    /// The checks, in output order.
    pub checks: Vec<Check>,
}

impl Doctor {
    /// The number of checks at a severity.
    pub fn count(&self, severity: Severity) -> usize {
        self.checks
            .iter()
            .filter(|check| check.severity == severity)
            .count()
    }
}

/// The options of `doctor`.
#[derive(Debug, Clone, Default)]
pub struct DoctorOptions {
    /// Query the login state of managed entries.
    pub auth: bool,
    /// The store flag and target of the recovery commands of the hints.
    pub recovery: Recovery,
}

/// What the store checks could load.
struct Loaded {
    config: Option<Config>,
    state: Option<State>,
    /// `approvals.toml`; `None` when it is corrupt or the store is not
    /// initialized.
    approvals: Option<Approvals>,
    /// `bindings.toml`; `None` when it is corrupt or the store is not
    /// initialized.
    bindings: Option<crate::mcp::binding::Bindings>,
}

fn store_checks(paths: &StorePaths, recovery: &Recovery, checks: &mut Vec<Check>) -> Loaded {
    // `init` takes no target.
    let init = recovery.untargeted().hint("init");
    if !paths.is_initialized() {
        let error = Error::StoreNotInitialized {
            path: paths.root.clone(),
        };
        checks.push(Check::error(CheckId::Store, &error).hint(format!("run {init}")));
        return Loaded {
            config: None,
            state: None,
            approvals: None,
            bindings: None,
        };
    }
    // Loading `config.toml` also reads `state.toml`, and `state.toml` is
    // read against the targets of `config.toml`; each file's error is
    // reported once, under its own check.
    let valid_config = || {
        Check::ok(
            CheckId::Store,
            format!(
                "the store at {} is initialized; config.toml is valid (schema version {})",
                paths.root.display(),
                crate::mcp::config::SCHEMA_VERSION
            ),
        )
    };
    let config = match paths.load_config() {
        Ok(config) => {
            checks.push(valid_config());
            Some(config)
        }
        Err(error) if concerns(&error, &paths.state) => {
            checks.push(valid_config());
            None
        }
        Err(Error::InheritedSourceUnavailable { id, reason, path }) => {
            // The parent Dalo configuration, not the MCP `config.toml`:
            // unreadable, or a team source registered in it is refused.
            let dalo_config = path.clone().or_else(|| {
                paths
                    .parent_dalo_root()
                    .map(|parent| crate::store::StorePaths::new(parent.to_owned()).config_file)
            });
            let file = dalo_config.map_or_else(
                || "the Dalo configuration".to_owned(),
                |file| format!("the Dalo configuration {}", file.display()),
            );
            let error = Error::InheritedSourceUnavailable { id, reason, path };
            checks.push(Check::error(CheckId::Store, &error).hint(format!(
                "fix {file} with core Dalo (`dalo doctor` shows the problem; dalo mcp never changes that file); the checks that need the store are skipped"
            )));
            None
        }
        Err(error) => {
            checks.push(Check::error(CheckId::Store, &error).hint(
                "fix config.toml by hand (dalo mcp never rewrites a corrupt file); the checks that need the store are skipped",
            ));
            None
        }
    };
    let state = match state::load(paths) {
        Ok(state) => {
            checks.push(Check::ok(
                CheckId::State,
                format!(
                    "state.toml is valid ({} record{})",
                    state.records.len(),
                    if state.records.len() == 1 { "" } else { "s" }
                ),
            ));
            Some(state)
        }
        Err(error) if concerns(&error, &paths.state) => {
            checks.push(Check::error(CheckId::State, &error).hint(
                "fix state.toml by hand (dalo mcp never rewrites a corrupt file); the checks that need the store are skipped",
            ));
            None
        }
        Err(_) => {
            checks.push(Check::ok(
                CheckId::State,
                "state.toml is not checked, because config.toml cannot be read",
            ));
            None
        }
    };
    checks.push(match hashkey::load(paths) {
        Ok(Some(_)) => Check::ok(CheckId::HashKey, ".hash-key is valid"),
        Ok(None) => Check::warn(
            CheckId::HashKey,
            "the store has no .hash-key, so no display hashes are shown",
        )
        .hint(format!("run {init} to create it")),
        Err(error) => Check::error(CheckId::HashKey, &error).hint(format!(
            "remove .hash-key and run {init} to create a new one"
        )),
    });
    let approvals = sources::file_checks(paths, config.as_ref(), checks);
    let bindings = match crate::mcp::binding::load(paths) {
        Ok(bindings) => Some(bindings),
        Err(error) => {
            checks.push(Check::error(CheckId::CredentialBinding, &error).hint(
                "fix bindings.toml by hand (dalo mcp never rewrites a corrupt file); the checks that need the store are skipped",
            ));
            None
        }
    };
    Loaded {
        config,
        state,
        approvals,
        bindings,
    }
}

/// Whether `error` is about `file`: the file is corrupt, declares an
/// unsupported schema, or cannot be read.
fn concerns(error: &Error, file: &std::path::Path) -> bool {
    matches!(
        error,
        Error::ConfigCorrupt { path, .. }
            | Error::StateCorrupt { path, .. }
            | Error::SchemaUnsupported { path, .. }
            | Error::Io { path, .. }
            if path == file
    )
}

/// Whether dalo mcp has a reason to expect the harness: its file exists, or
/// the store records or selects entries for it.
fn expected(adapter: &dyn Adapter, env: &Environment, loaded: &Loaded) -> bool {
    let harness = adapter.harness();
    let file = adapter
        .locate(env, Scope::User)
        .is_ok_and(|location| location.file_exists);
    let recorded = loaded
        .state
        .as_ref()
        .is_some_and(|state| state.records.keys().any(|key| key.harness == harness));
    let selected = loaded.config.as_ref().is_some_and(|config| {
        config
            .selections
            .iter()
            .any(|selection| selection.harnesses.contains(harness))
    });
    file || recorded || selected
}

fn version_check(
    adapter: &dyn Adapter,
    env: &Environment,
    loaded: &Loaded,
    recovery: &Recovery,
) -> Check {
    let harness = adapter.harness();
    let program = adapter.program();
    let verified = adapter.verified_versions().join(", ");
    let check = match version::probe(adapter, env, &ProcessRunner::default()) {
        Probe::NotFound if !expected(adapter, env, loaded) => Check::ok(
            CheckId::HarnessVersion,
            format!("`{program}` is not on PATH, and nothing of {} is configured or managed", harness.as_str()),
        ),
        Probe::NotFound => {
            let hint = if adapter.apply_mode() == adapter::ApplyMode::HarnessCli {
                format!("dalo mcp writes {} only through `{program}`; install it or put it on PATH", harness.as_str())
            } else {
                format!("dalo mcp edits the {} configuration directly, but cannot check the version; put `{program}` on PATH", harness.as_str())
            };
            Check::warn(
                CheckId::HarnessVersion,
                format!("`{program}` is not on PATH"),
            )
            .hint(hint)
        }
        Probe::Version(found) if adapter.verified_versions().contains(&found.as_str()) => {
            Check::ok(
                CheckId::HarnessVersion,
                format!("`{program} --version` reports {found}, a verified version"),
            )
            .verified(true)
        }
        Probe::Version(found) => match version::newer_patch(&found, adapter.verified_versions()) {
            Some(newest) => Check::ok(
                CheckId::HarnessVersion,
                format!("`{program} --version` reports {found}, which is newer than the newest verified version {newest}; it is not verified yet"),
            ),
            None => Check::warn(
                CheckId::HarnessVersion,
                format!("`{program} --version` reports {found}, which dalo mcp was not verified against (verified: {verified})"),
            ),
        }
        .hint(format!(
            "dalo mcp may still work; check {} before writing",
            recovery.hint("sync --dry-run")
        ))
        .verified(false),
        Probe::Unrecognized => Check::warn(
            CheckId::HarnessVersion,
            format!("`{program} --version` printed no recognizable version (its output is not shown)"),
        )
        .hint(format!("dalo mcp was verified against {verified}")),
        Probe::Failed(reason) => Check::warn(
            CheckId::HarnessVersion,
            format!("`{program} --version` failed ({reason}); its output is not shown"),
        )
        .hint(format!("dalo mcp was verified against {verified}")),
    };
    check.harness(harness)
}

/// One `ok` check when a check kind found nothing.
fn or_ok(checks: &mut Vec<Check>, found: Vec<Check>, check: CheckId, message: &str) {
    if found.is_empty() {
        checks.push(Check::ok(check, message));
    } else {
        checks.extend(found);
    }
}

/// The checks that build on the loaded store, in report order, with the
/// message of the `ok` check for a kind that found nothing. `true` marks
/// the kinds found in the inventory, which are left out without one.
const STORE_GROUPS: &[(CheckId, bool, &str)] = &[
    (
        CheckId::HarnessConfig,
        true,
        "every discovered harness file could be read",
    ),
    (
        CheckId::Drift,
        true,
        "no managed entry was changed outside Dalo MCP",
    ),
    (
        CheckId::LocationChanged,
        true,
        "every record is for the current harness files",
    ),
    (CheckId::Pending, true, "no write is pending"),
    (
        CheckId::RecurringVanish,
        false,
        "no managed entry vanished repeatedly",
    ),
    (
        CheckId::Shadowing,
        true,
        "no managed entry is shadowed by a narrower scope",
    ),
    (
        CheckId::StaticToken,
        false,
        "no definition uses a static token where OAuth is possible",
    ),
    (
        CheckId::PendingApproval,
        false,
        "no selected server waits for approval",
    ),
    (
        CheckId::InsecureHttp,
        false,
        "no selected definition opts into non-loopback cleartext HTTP",
    ),
    (
        CheckId::NameLength,
        true,
        "every unmanaged entry name fits the name limit",
    ),
];

/// The findings of the checks that build on the inventory.
fn inventory_findings(
    inventory: &Inventory,
    state: Option<&State>,
    recovery: &Recovery,
) -> Vec<Check> {
    let mut found = Vec::new();
    for harness in &inventory.harnesses {
        let name = harness.harness.as_str();
        for scope in &harness.scopes {
            if let Some(error) = &scope.error {
                let user = scope.scope == adapter::DiscoveredScope::User;
                let mut check =
                    Check::error(CheckId::HarnessConfig, error).harness(harness.harness);
                check.message =
                    format!("{name} {} scope: {}", scope.scope.as_str(), error.message());
                if user {
                    check = check.hint("fix the file by hand; sync, status and uninstall cannot plan this harness until then");
                } else {
                    check.severity = Severity::Warn;
                    check = check.hint("fix the file by hand; the harness may ignore or refuse it");
                }
                found.push(check);
            }
            for entry in &scope.entries {
                if scope.scope == adapter::DiscoveredScope::User {
                    let class = match entry.class {
                        Class::Drifted => Some(
                            Check::warn(
                                CheckId::Drift,
                                format!("`{}` was changed outside Dalo MCP", entry.name),
                            )
                            .hint(format!(
                                "run {} to accept the change, or {} to keep it unmanaged",
                                recovery.hint(&format!(
                                    "sync --provider {name} --take-over {}",
                                    entry.name
                                )),
                                recovery
                                    .hint(&format!("unmanage {} --provider {name}", entry.name)),
                            )),
                        ),
                        Class::LocationChanged => Some(
                            Check::warn(
                                CheckId::LocationChanged,
                                format!("`{}` is recorded for another {name} file", entry.name),
                            )
                            .hint(format!(
                                "run {} to manage it at the current location",
                                recovery.hint(&format!("sync --provider {name} --relocate"))
                            )),
                        ),
                        Class::Pending => Some(
                            Check::warn(
                                CheckId::Pending,
                                format!("a write of `{}` was interrupted", entry.name),
                            )
                            .hint(format!("run {} to settle it", recovery.hint("sync"))),
                        ),
                        _ => None,
                    };
                    if let Some(check) = class {
                        found.push(check.harness(harness.harness).server(&entry.name));
                    }
                    let owned = !matches!(entry.class, Class::Unmanaged | Class::Local);
                    if owned {
                        let origin = state.and_then(|state| {
                            state
                                .records
                                .iter()
                                .find(|(key, _)| {
                                    key.harness == harness.harness && key.name == entry.name
                                })
                                .and_then(|(_, record)| record.meta.adopted_from.as_ref())
                                .and_then(|from| match &from.scope {
                                    OriginScope::Project { root } => Some(root.clone()),
                                    OriginScope::User => None,
                                })
                        });
                        for shadow in &entry.shadowed_in {
                            let path = shadow.path.display();
                            let check = if shadow.scope == "project"
                                && origin.as_ref() == Some(&shadow.path)
                            {
                                Check::warn(
                                    CheckId::Shadowing,
                                    format!("`{}` is shadowed in {path} by the project-scope entry it was adopted from, which still holds its literals", entry.name),
                                )
                                .hint("remove the entry from the project's configuration by hand, so the project uses the managed entry and the literals are gone")
                            } else {
                                Check::warn(
                                    CheckId::Shadowing,
                                    format!("`{}` is shadowed by a {}-scope entry in {path}; {name} uses that entry there", entry.name, shadow.scope),
                                )
                                .hint("remove or rename the narrower entry if the managed one should apply there")
                            };
                            found.push(check.harness(harness.harness).server(&entry.name));
                        }
                    }
                }
                if matches!(entry.class, Class::Unmanaged | Class::Local)
                    && entry.name.chars().count() > MAX_NAME_LEN
                {
                    found.push(
                        Check::warn(
                            CheckId::NameLength,
                            format!(
                                "the {} entry `{}` has a name longer than {MAX_NAME_LEN} characters; dalo mcp cannot adopt or manage it",
                                scope.scope.as_str(),
                                entry.name
                            ),
                        )
                        .hint("rename it in the harness if dalo mcp should manage it")
                        .harness(harness.harness)
                        .server(&entry.name),
                    );
                }
            }
        }
    }
    found
}

fn vanish_checks(state: &State, recovery: &Recovery) -> Vec<Check> {
    state
        .records
        .iter()
        .filter(|(_, record)| record.meta.vanish_count >= 2)
        .map(|(key, record)| {
            Check::warn(
                CheckId::RecurringVanish,
                format!(
                    "`{}` was removed outside dalo mcp and re-added {} times (last at {} Unix time)",
                    key.name,
                    record.meta.vanish_count,
                    record.meta.last_vanish.unwrap_or_default()
                ),
            )
            .hint(format!(
                "something keeps removing it (a running {} session can rewrite its configuration from memory); close it before syncing, or run {}",
                key.harness.as_str(),
                recovery.hint(&format!("unmanage {} --provider {}", key.name, key.harness.as_str())),
            ))
            .harness(key.harness)
            .server(&key.name)
        })
        .collect()
}

/// Why owned rules in a valid file can still have no effect, and where
/// Claude Code says so.
const INVALID_SETTINGS_HINT: &str = "Claude Code ignores the whole user settings file when a key fails its schema, and owned rules then have no effect; run `claude doctor` and check its \"Invalid settings\" section";

/// What the next sync does with a missing owned `deny` or `ask`: it re-adds it in every entry state, fail closed;
/// only a rule the `tool_policy` no longer sets, for an entry that is
/// synced normally, is released instead.
const RE_ADD_HINT: &str = "the next `dalo mcp sync` re-adds a missing owned `deny` or `ask` rule; only when the server's `tool_policy` no longer sets it and its entry syncs normally does the sync drop the record instead";

/// Rules recorded for another settings file: `status` and `doctor` do not
/// read it, the next sync still re-adds a lost owned `deny` or `ask` there
/// while the entry is frozen, and `sync --relocate` releases them there.
/// Both commands are scoped to Claude Code, the only provider with rules.
fn location_changed_hint(recovery: &Recovery) -> String {
    format!(
        "the rules are recorded for another Claude Code user settings file than the target's current one, which `status` and `doctor` do not read; the next {} still re-adds a missing owned `deny` or `ask` rule there, and {} leaves them there unowned and writes the rules at the current file",
        recovery.hint("sync --provider claude"),
        recovery.hint("sync --provider claude --relocate"),
    )
}

/// The `permission_rules` checks of the target's owned `deny` and `ask`
/// rule records, one per server that has a finding, or one `ok`; `None`
/// when the store holds no such record (the check is left out). Read-only:
/// the settings file is read through the adapter's check and only owned
/// rule strings and reason codes reach a message.
fn permission_rule_checks(
    state: &State,
    env: &Environment,
    recovery: &Recovery,
) -> Option<Vec<Check>> {
    let servers = crate::mcp::state::rule::verified_by_server(&state.rules);
    if servers.is_empty() {
        return None;
    }
    let settings = adapter::claude::SettingsView::new(env);
    let mut checks = Vec::new();
    for (server, keys) in servers {
        let check = match settings.check(keys.iter().map(|key| key.as_check())) {
            adapter::claude::RuleCheck::Present => continue,
            adapter::claude::RuleCheck::Missing(missing) => {
                let rules: Vec<String> = missing
                    .iter()
                    .map(|(array, rule)| format!("`{rule}` ({})", array.key()))
                    .collect();
                Check::warn(
                    CheckId::PermissionRules,
                    format!(
                        "`{server}`: {} owned permission rule{} missing from the Claude Code user settings file: {}",
                        missing.len(),
                        if missing.len() == 1 { " is" } else { "s are" },
                        rules.join(", ")
                    ),
                )
                .hint(format!("{RE_ADD_HINT}; {INVALID_SETTINGS_HINT}"))
            }
            adapter::claude::RuleCheck::CannotVerify(reason) => {
                let hint = if reason == adapter::claude::LOCATION_CHANGED {
                    location_changed_hint(recovery)
                } else {
                    "dalo mcp cannot read the Claude Code user settings file (it never rewrites a refused file); fix it by hand".to_owned()
                };
                Check::new(
                    CheckId::PermissionRules,
                    Severity::Error,
                    format!("`{server}`: cannot verify the owned permission rules in the Claude Code user settings file"),
                )
                .code(reason)
                .hint(format!("{hint}; {INVALID_SETTINGS_HINT}"))
            }
        };
        checks.push(check.harness(Harness::Claude).server(server));
    }
    if checks.is_empty() {
        checks.push(
            Check::ok(
                CheckId::PermissionRules,
                "every owned `deny` and `ask` permission rule is in the Claude Code user settings file",
            )
            .hint(INVALID_SETTINGS_HINT)
            .harness(Harness::Claude),
        );
    }
    Some(checks)
}

fn static_token_checks(resolution: &Resolution) -> Vec<Check> {
    resolution
        .servers
        .iter()
        .filter(|server| server.status == Status::Resolved)
        .filter_map(|server| match &server.definition.as_ref()?.transport {
            Transport::Http {
                auth: Auth::BearerEnv {
                    var,
                    oauth_supported: true,
                },
                ..
            } => Some(
                Check::warn(
                    CheckId::StaticToken,
                    format!("`{}` sends a static bearer token from `{var}`, although the server supports OAuth", server.name),
                )
                .hint("prefer `auth = { type = \"oauth\" }` in the definition, so no long-lived token is needed")
                .server(&server.name),
            ),
            _ => None,
        })
        .collect()
}

fn login_checks(
    paths: &StorePaths,
    inventory: &Inventory,
    env: &Environment,
    recovery: &Recovery,
) -> Vec<Check> {
    let mut checks = Vec::new();
    for harness in &inventory.harnesses {
        let Some(adapter) = adapter::adapter_for(harness.harness) else {
            continue;
        };
        let names: Vec<String> = harness
            .scopes
            .iter()
            .filter(|scope| scope.scope == adapter::DiscoveredScope::User)
            .flat_map(|scope| scope.entries.iter())
            .filter(|entry| matches!(entry.class, Class::Managed | Class::Drifted))
            .map(|entry| entry.name.clone())
            .collect();
        for (name, login) in login_states(adapter, env, &names) {
            let check = match login {
                LoginState::LoggedIn | LoginState::NotApplicable => {
                    Check::ok(CheckId::Login, format!("`{name}`: {}", login.as_str()))
                }
                LoginState::NeedsLogin => {
                    Check::warn(CheckId::Login, format!("`{name}` needs a login")).hint(format!(
                        "run {}",
                        recovery
                            .on_target(paths.target.as_ref().map(|target| target.id.as_str()))
                            .login_hint(harness.harness, &name)
                    ))
                }
                LoginState::Unknown => Check::warn(
                    CheckId::Login,
                    format!("the login state of `{name}` could not be determined"),
                )
                .hint(format!(
                    "check that `{}` is on PATH and the server is reachable",
                    adapter.program()
                )),
            };
            checks.push(check.harness(harness.harness).server(&name));
        }
    }
    checks
}

/// Runs every check.
pub fn build(
    paths: &StorePaths,
    env: &Environment,
    options: &DoctorOptions,
    warnings: &mut Vec<String>,
) -> Result<Doctor> {
    let mut checks = Vec::new();
    let loaded = store_checks(paths, &options.recovery, &mut checks);
    for adapter in adapter::registry() {
        if !paths.accepts(adapter.harness()) {
            continue;
        }
        checks.push(version_check(*adapter, env, &loaded, &options.recovery));
    }
    if !paths.is_initialized() {
        checks.push(sources::git_check(&Config::default(), env));
    } else if let Some(config) = &loaded.config {
        checks.push(sources::git_check(config, env));
    }
    let store_ok = !paths.is_initialized()
        || (loaded.config.is_some()
            && loaded.state.is_some()
            && loaded.approvals.is_some()
            && loaded.bindings.is_some());
    // The one shared resolution of the store; `None` when it cannot be
    // read (then `store_ok` is false) or is not initialized.
    let resolution = match (&loaded.config, &loaded.approvals) {
        (Some(config), Some(approvals)) => Some(load_resolution(paths, config, approvals)),
        _ => None,
    };
    // The inventory reports its own key warnings; the `hash_key` check
    // covers them.
    let mut ignored = Vec::new();
    let inventory = if store_ok {
        match inventory::build(paths, env, &InventoryOptions::default(), &mut ignored) {
            Ok(inventory) => Some(inventory),
            Err(error) => {
                checks.push(Check::error(CheckId::Discovery, &error).hint(format!(
                    "the harness files could not be discovered, so the checks that build on them are skipped; fix the error and run {} again",
                    options.recovery.hint("doctor")
                )));
                None
            }
        }
    } else {
        None
    };
    if store_ok {
        let state = loaded.state.as_ref();
        let recovery = &options.recovery;
        // Every finding on the loaded store; the kinds of the inventory are
        // left out without one, the others need the loaded store only.
        let mut found = inventory
            .as_ref()
            .map(|inventory| inventory_findings(inventory, state, recovery))
            .unwrap_or_default();
        found.extend(
            state
                .map(|state| vanish_checks(state, recovery))
                .unwrap_or_default(),
        );
        if let Some(resolution) = &resolution {
            found.extend(static_token_checks(resolution));
            found.extend(sources::pending_checks(resolution, recovery));
            found.extend(sources::insecure_http_checks(resolution));
        }
        for (id, of_inventory, message) in STORE_GROUPS {
            if *of_inventory && inventory.is_none() {
                continue;
            }
            let group = found.iter().filter(|check| check.check == *id).cloned();
            or_ok(&mut checks, group.collect(), *id, message);
        }
        if paths.accepts(Harness::Claude)
            && let Some(found) =
                state.and_then(|state| permission_rule_checks(state, env, recovery))
        {
            checks.extend(found);
        }
        if let (Some(bindings), Some(approvals)) = (&loaded.bindings, &loaded.approvals)
            && let Some(found) = bindings::checks(paths, env, bindings, approvals, recovery)
        {
            checks.extend(found);
        }
    }
    checks.push(
        Check::ok(
            CheckId::CredentialNames,
            "Claude Code reads some variables as empty in a remote server's URL and headers; dalo-mcp's list of these credential names can be incomplete",
        )
        .hint("if a header variable reaches a Claude Code server empty, rename the variable")
        .harness(Harness::Claude),
    );
    checks.push(
        Check::ok(
            CheckId::ManagedPolicy,
            "managed_policy deny lists (Claude Code managed settings) can block user servers, and dalo mcp cannot see them",
        )
        .hint("if a synced server does not show up in Claude Code, ask your administrator about managed MCP policies")
        .harness(Harness::Claude),
    );
    if options.auth {
        warnings.push(AUTH_WARNING.to_owned());
        match &inventory {
            Some(inventory) => {
                let found = login_checks(paths, inventory, env, &options.recovery);
                or_ok(
                    &mut checks,
                    found,
                    CheckId::Login,
                    "no managed entry to query",
                );
            }
            None if store_ok => checks.push(Check::warn(
                CheckId::Login,
                "the login state was not queried, because the harness files could not be discovered (see the `discovery` check)",
            )),
            None => checks.push(Check::warn(
                CheckId::Login,
                "the login state was not queried, because the store cannot be read",
            )),
        }
    }
    Ok(Doctor {
        store: paths.root.clone(),
        repository: inventory.map(|inventory| inventory.repository),
        auth: options.auth,
        checks,
    })
}

/// Runs `doctor` and renders it; the error is `doctor-failed` when a check
/// is at `error`, with the report as `data`.
pub fn doctor(
    paths: &StorePaths,
    env: &Environment,
    options: &DoctorOptions,
    warnings: &mut Vec<String>,
) -> Result<(Report, Option<Error>)> {
    let doctor = build(paths, env, options, warnings)?;
    let errors = doctor.count(Severity::Error);
    let error = (errors > 0).then_some(Error::DoctorFailed { count: errors });
    Ok((
        Report::new(render::json(&doctor), render::text(&doctor)),
        error,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A discovery that fails is an `error` check with its code; the checks
    /// that need the store only still run, and `--auth` says why nothing
    /// was queried.
    #[test]
    fn a_failed_discovery_should_be_an_error_check() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().join("store"));
        crate::mcp::store::init(&paths, false).unwrap();
        let env = Environment {
            home: Some(temp.path().join("home").into_os_string()),
            claude_config_dir: Some(temp.path().join("claude").into_os_string()),
            codex_home: Some(temp.path().join("codex").into_os_string()),
            path: Some(temp.path().join("empty-bin").into_os_string()),
            cwd: None,
            antigravity_config_dir: None,
            dalo_store: None,
        };
        let mut warnings = Vec::new();
        let doctor = build(
            &paths,
            &env,
            &DoctorOptions {
                auth: true,
                ..DoctorOptions::default()
            },
            &mut warnings,
        )
        .unwrap();
        let ids: Vec<&str> = doctor
            .checks
            .iter()
            .map(|check| check.check.as_str())
            .collect();
        assert!(!ids.contains(&"harness_config"), "{ids:?}");
        assert!(ids.contains(&"recurring_vanish"), "{ids:?}");
        assert!(ids.contains(&"static_token"), "{ids:?}");
        let discovery = doctor
            .checks
            .iter()
            .find(|check| check.check == CheckId::Discovery)
            .unwrap();
        assert_eq!(discovery.severity, Severity::Error);
        assert_eq!(discovery.code, Some("cwd_unavailable"));
        assert!(discovery.hint.is_some());
        let login = doctor
            .checks
            .iter()
            .find(|check| check.check == CheckId::Login)
            .unwrap();
        assert!(
            login.message.contains("could not be discovered"),
            "{}",
            login.message
        );
        assert_eq!(doctor.count(Severity::Error), 1);

        assert_eq!(Severity::Warn.as_str(), "warn");
        assert_eq!(CheckId::RecurringVanish.as_str(), "recurring_vanish");
        assert_eq!(CheckId::HashKey.as_str(), "hash_key");
        assert!(Severity::Error > Severity::Warn && Severity::Warn > Severity::Ok);
    }

    /// An unreadable parent Dalo configuration is reported under the store
    /// check with a hint that names that file and `dalo doctor`, not the MCP
    /// `config.toml`.
    #[test]
    fn an_unreadable_parent_dalo_config_should_name_that_file() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join(".dalo");
        let paths = StorePaths::new(parent.join("mcp"));
        std::fs::create_dir_all(&parent).unwrap();
        crate::mcp::store::init(&paths, false).unwrap();
        // The hint names the canonical path (`/private/var/...` on macOS).
        let dalo_config = std::fs::canonicalize(&parent).unwrap().join("config.toml");
        std::fs::write(&dalo_config, "sources = [\n").unwrap();
        let env = Environment {
            home: Some(temp.path().join("home").into_os_string()),
            claude_config_dir: Some(temp.path().join("claude").into_os_string()),
            codex_home: Some(temp.path().join("codex").into_os_string()),
            path: Some(temp.path().join("empty-bin").into_os_string()),
            cwd: None,
            antigravity_config_dir: None,
            dalo_store: None,
        };
        let mut warnings = Vec::new();
        let doctor = build(&paths, &env, &DoctorOptions::default(), &mut warnings).unwrap();
        let store = doctor
            .checks
            .iter()
            .find(|check| check.check == CheckId::Store)
            .unwrap();
        assert_eq!(store.severity, Severity::Error);
        assert_eq!(store.code, Some("inherited_source_unavailable"));
        let hint = store.hint.as_deref().unwrap();
        assert!(
            hint.starts_with(&format!(
                "fix the Dalo configuration {} with core Dalo (`dalo doctor`",
                dalo_config.display()
            )),
            "{hint}"
        );
        assert!(!hint.contains("fix config.toml by hand"), "{hint}");
    }
}
