//! The sync executor: store lock, write state, adapter apply, and promotion
//! or revert. The report model and its rendering live in `report`.
//!
//! [`sync`] takes the store lock itself; [`sync_under_lock`] runs under a
//! lock its caller holds (adoption writes the definition and the selection
//! first, under the same lock). [`SyncOptions::only`] limits a run to some
//! servers, and [`SyncOptions::bound`] binds take-overs to expected entry
//! hashes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::policy;
use super::report::{self, HarnessReport, HarnessStatus, Outcome};
use super::rule_changes::{CODEX_INHERITED, DENY_RESTORED, RuleChangeKind, RuleOutcome};
use super::rule_sync::{Exec, RuleHooks, RuleSync};
use super::widening::Baseline;
use super::{
    BoundTakeOver, Desired, HeldReason, Operation, PlanInput, PlanStatus, PlannedEntry,
    RecordChange, plan_harness,
};
use crate::mcp::adapter::{
    self, Adapter, ApplyContext, ApplyMode, EntryOutcome, EntryResult, Gap, HarnessPlan,
    HarnessRead, Hooks, Intent, Journal, Scope, VarLookup, WriteOp,
};
use crate::mcp::approval;
use crate::mcp::binding::{self, Binding, BindingLookup, Bindings};
use crate::mcp::config::Harness;
use crate::mcp::definition::Definition;
use crate::mcp::error::{Error, Result};
use crate::mcp::hashkey::{self, HashKey};
use crate::mcp::output::Report;
use crate::mcp::resolver::{HoldReason, Resolution, Status};
use crate::mcp::source::{
    inherited, load_snapshots, remember_inherited_choices, resolve_snapshots,
};
use crate::mcp::state::{self, Hashes, Record, RecordKey, RecordState, Settled, State};
use crate::mcp::store::{self, Environment, StoreLock, StorePaths};
use crate::mcp::suggest::suggest;
use crate::mcp::target::{Registry, TargetState};
use crate::process::ProcessRunner;

/// The notice part of an entry whose settings file was refused in the
/// loosening half, after its entry step ran.
const REFUSED_AFTER_ENTRY: &str = "the Claude Code user settings file was refused after the entry step; the remaining permission rules of this entry wait until it is fixed";

/// Test seams of the executor, for failure injection. Not part of the
/// stable API.
#[doc(hidden)]
#[derive(Default)]
pub struct SyncHooks<'a> {
    /// Seams inside the adapter's apply.
    pub adapter: Hooks<'a>,
    /// Runs after a successful apply and before the records are promoted.
    /// An error stops the run at once, as a crash would: the `pending`
    /// records stay for the next sync to settle.
    pub before_promote: Option<&'a dyn Fn() -> Result<()>>,
    /// Seams of the Claude Code permission-rule writes.
    pub rules: RuleHooks<'a>,
}

/// The options of `sync`.
#[derive(Default)]
pub struct SyncOptions<'a> {
    /// Plan and report only: no lock, no writes.
    pub dry_run: bool,
    /// The harnesses to sync; empty means every adapter.
    pub harnesses: BTreeSet<Harness>,
    /// Names whose actual entries are accepted as owned, whatever their
    /// content (`sync --take-over`).
    pub take_over: BTreeSet<String>,
    /// The servers to plan, write and report; empty means every server.
    /// Records of other servers are not settled or changed.
    pub only: BTreeSet<String>,
    /// Take-overs bound to the entry hash the caller saw, per harness and
    /// name, with the adoption provenance to record. An entry whose actual
    /// hash differs fails its harness with `adopt-entry-changed` (exit 3)
    /// before anything is journaled.
    pub bound: BTreeMap<Harness, BTreeMap<String, BoundTakeOver>>,
    /// Rewrite recorded paths to the newly resolved location.
    pub relocate: bool,
    /// The store flag and target of the commands the notices suggest.
    pub recovery: crate::mcp::next::Recovery,
    /// Looks up a variable of dalo-mcp's environment (for `client_secret_env`);
    /// `None` reads the process environment.
    pub var: Option<VarLookup<'a>>,
    /// Test seams.
    pub hooks: SyncHooks<'a>,
}

/// Writes `pending` records before the adapter persists anything.
struct StateJournal<'a> {
    state: &'a mut State,
    paths: &'a StorePaths,
    lock: &'a StoreLock,
    harness: Harness,
    scope: Scope,
    file: &'a Path,
    planned: &'a [PlannedEntry],
    warnings: &'a mut Vec<String>,
}

impl Journal for StateJournal<'_> {
    fn intend(&mut self, intents: &[Intent]) -> Result<()> {
        self.paths.check_target_destinations()?;
        for intent in intents {
            let key = RecordKey {
                harness: self.harness,
                scope: self.scope,
                name: intent.name.clone(),
            };
            let planned = self.planned.iter().find(|entry| entry.name == intent.name);
            // The hashes the entry was planned from, after a take-over or a
            // relocation, not the possibly older stored ones.
            let previous = planned.and_then(|entry| entry.previous.clone());
            let expected = match (&intent.expected_readback, planned) {
                (Some(readback), Some(entry)) => Some(Hashes {
                    sent: entry
                        .rendered
                        .as_ref()
                        .map(|rendered| rendered.sent_hash.clone())
                        .unwrap_or_default(),
                    readback: readback.clone(),
                    definition_hash: entry.definition_hash.clone().unwrap_or_default(),
                    written: true,
                }),
                _ => None,
            };
            let record = Record {
                file: self.file.to_path_buf(),
                time: state::now(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                state: RecordState::Pending {
                    op: intent.kind,
                    expected,
                    previous,
                },
                meta: planned.map(|entry| entry.meta.clone()).unwrap_or_default(),
            };
            self.state.records.insert(key, record);
        }
        let warning = state::save(self.paths, self.lock, self.state)?;
        self.warnings
            .extend(warning.map(|warning| warning.to_string()));
        Ok(())
    }
}

/// What the resolver wants for each server selected for a harness. Also the
/// input of the read-only inventory classification. A `revoked` server is
/// left out, so the planner removes an owned entry as for an unselected
/// one. A resolved server is rendered with its credential binding in this
/// view, if any; a held one is unaffected by it.
pub(crate) fn desired_for(
    adapter: &dyn Adapter,
    resolution: &Resolution,
    bindings: BindingLookup<'_>,
) -> BTreeMap<String, Desired> {
    let harness = adapter.harness();
    resolution
        .servers
        .iter()
        .filter(|server| server.harnesses.contains(harness))
        .filter_map(|server| {
            let desired = match server.status {
                Status::Resolved => match &server.definition {
                    Some(definition) => render_desired(
                        adapter,
                        &server.name,
                        definition,
                        bindings.get(&server.name, harness),
                    ),
                    // A resolved server always has a definition; fail
                    // closed if not.
                    None => Desired::Held(HeldReason::InvalidWinner),
                },
                Status::Hold => Desired::Held(match server.reason {
                    Some(HoldReason::InvalidWinner) | None => HeldReason::InvalidWinner,
                    Some(HoldReason::SourceUnavailable) => HeldReason::SourceUnavailable,
                    Some(HoldReason::PendingApproval) => HeldReason::PendingApproval,
                    Some(HoldReason::RiskNotAccepted) => HeldReason::RiskNotAccepted,
                }),
                Status::NotOffered => Desired::Held(HeldReason::NotOffered),
                Status::Revoked if harness == Harness::Codex => Desired::Revoked,
                Status::Revoked => return None,
            };
            Some((server.name.clone(), desired))
        })
        .collect()
}

/// The rendering of a resolved server for one harness, with its credential
/// binding: one that no longer fits the definition blocks the entry.
fn render_desired(
    adapter: &dyn Adapter,
    name: &str,
    definition: &Definition,
    binding: Option<&Binding>,
) -> Desired {
    let harness = adapter.harness();
    let mut rendered = binding::render(adapter, definition, binding);
    rendered
        .gaps
        .extend(adapter::foreign_security_gaps(adapter, definition));
    if adapter.reserved_names().contains(&name) {
        rendered.gaps.push(Gap::important(
            "name",
            format!("the name is reserved by {}", harness.as_str()),
        ));
    }
    Desired::Render {
        rendered,
        definition_hash: definition.definition_hash(),
    }
}

/// Settles the `pending` records of a harness location against what was
/// read, for the servers in `only` (every server when it is empty). A
/// record for another file (after a crash and a changed `CODEX_HOME`) is
/// left pending: it is reported as a location change and settled once its
/// file is read again. Returns notices for what was settled.
pub(super) fn settle_pending(
    state: &mut State,
    harness: Harness,
    scope: Scope,
    read: &HarnessRead,
    only: &BTreeSet<String>,
) -> Vec<String> {
    let pending: Vec<RecordKey> = state
        .records
        .iter()
        .filter(|(key, record)| {
            key.harness == harness
                && key.scope == scope
                && (only.is_empty() || only.contains(&key.name))
                && record.file == read.location.file
                && matches!(record.state, RecordState::Pending { .. })
        })
        .map(|(key, _)| key.clone())
        .collect();
    let mut notices = Vec::new();
    for key in pending {
        let raw = read.entries.get(&key.name);
        let local = state.records[&key].meta.policy_ownership
            == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local;
        let projected = raw.and_then(super::local::project);
        if local && raw.is_some() && projected.is_none() {
            notices.push(format!("an interrupted write of `{}` remains pending: invalid harness-local approval settings", key.name));
            continue;
        }
        let actual = if local { projected.as_ref() } else { raw }.map(|entry| entry.hash.as_str());
        let (record, settled) = state::settle(&state.records[&key], actual);
        let verb = match settled {
            Settled::Promoted => "completed",
            Settled::Reverted => "reverted",
            Settled::Dropped => "settled",
        };
        notices.push(format!("an interrupted write of `{}` was {verb}", key.name));
        match record {
            Some(record) => {
                state.records.insert(key, record);
            }
            None => {
                state.records.remove(&key);
            }
        }
    }
    notices
}

struct Context<'a> {
    paths: &'a StorePaths,
    env: &'a Environment,
    lock: Option<&'a StoreLock>,
    options: &'a SyncOptions<'a>,
    resolution: &'a Resolution,
    /// The display-hash key, for hashes of entries dalo mcp did not write.
    key: Option<&'a HashKey>,
    /// The records of every target at the start of the run (`widening`).
    baseline: &'a Baseline,
    /// `bindings.toml`, loaded once per run.
    bindings: &'a Bindings,
}

impl Context<'_> {
    fn in_scope(&self, name: &str) -> bool {
        self.options.only.is_empty() || self.options.only.contains(name)
    }
}

/// The first bound take-over whose entry changed since the caller saw it.
fn changed_entry(
    bound: Option<&BTreeMap<String, BoundTakeOver>>,
    read: &HarnessRead,
) -> Option<String> {
    bound?.iter().find_map(|(name, take)| {
        let expected = take.expected.as_ref()?;
        let unchanged = read.entries.get(name).is_some_and(|actual| {
            if expected.local_observation {
                actual
                    .value
                    .as_ref()
                    .and_then(|raw| {
                        crate::mcp::adapter::codex::ownership::observation_hash(raw.value())
                    })
                    .is_some_and(|hash| expected.matches(&hash))
            } else {
                expected.matches(&actual.hash)
            }
        });
        (!unchanged).then(|| name.clone())
    })
}

fn sync_harness(
    context: &Context<'_>,
    adapter: &dyn Adapter,
    scope: Scope,
    state: &mut State,
    warnings: &mut Vec<String>,
) -> Result<HarnessReport> {
    let harness = adapter.harness();
    let mut report = HarnessReport::new(harness, scope);
    let lookup = BindingLookup::new(context.bindings, context.paths);
    let desired: BTreeMap<String, Desired> = desired_for(adapter, context.resolution, lookup)
        .into_iter()
        .filter(|(name, _)| context.in_scope(name))
        .collect();
    let mut revocation_changed = false;
    for (key, record) in &mut state.records {
        if key.harness == harness
            && key.scope == scope
            && record.meta.policy_ownership
                == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
            && !record.meta.revocation_blocked
            && matches!(desired.get(&key.name), Some(Desired::Revoked))
        {
            record.meta.revocation_blocked = true;
            revocation_changed = true;
        }
    }
    if let (true, Some(lock)) = (revocation_changed, context.lock) {
        let warning = state::save(context.paths, lock, state)?;
        warnings.extend(warning.map(|warning| warning.to_string()));
    }
    let location = match adapter.locate(context.env, scope) {
        Ok(location) => location,
        Err(error) => return Ok(report.failed(error)),
    };
    report.file = Some(location.file.clone());
    if !location.present() {
        report.status = HarnessStatus::NotPresent;
        report.notices.push("harness not present".to_owned());
        return Ok(report);
    }
    let read = match adapter.read(&location) {
        Ok(read) => read,
        Err(error) => return Ok(report.failed(error)),
    };
    let bound = context.options.bound.get(&harness);
    if let Some(name) = changed_entry(bound, &read) {
        return Ok(report.failed(Error::AdoptEntryChanged {
            entry: format!("{}:{}:{name}", harness.as_str(), scope.as_str()),
        }));
    }
    let only = &context.options.only;
    let before = state.clone();
    report
        .notices
        .extend(settle_pending(state, harness, scope, &read, only));
    let in_scope = |name: &str| context.in_scope(name);
    let mut rule_sync = if harness == Harness::Claude {
        RuleSync::start(
            context.env,
            context.resolution,
            state,
            &in_scope,
            &context.options.recovery,
        )
    } else {
        None
    };
    let records: BTreeMap<String, Record> = state
        .records
        .iter()
        .filter(|(key, _)| {
            key.harness == harness && key.scope == scope && context.in_scope(&key.name)
        })
        .map(|(key, record)| (key.name.clone(), record.clone()))
        .collect();
    let mut take_over = context.options.take_over.clone();
    take_over.extend(
        bound
            .into_iter()
            .flatten()
            .filter(|(_, take)| take.expected.is_some())
            .map(|(name, _)| name.clone()),
    );
    let mut planned = plan_harness(&PlanInput {
        adapter,
        read: &read,
        records: &records,
        desired: &desired,
        take_over: &take_over,
        relocate: context.options.relocate,
    });
    // An adopted entry's record (and any record its write creates) carries
    // the adoption provenance.
    for entry in &mut planned.entries {
        if entry.desired
            && (entry.write.is_some() || entry.operation == Operation::Unchanged)
            && let Some(source) = context
                .resolution
                .servers
                .iter()
                .find(|server| server.name == entry.name)
                .and_then(|server| server.source.as_ref())
            && entry.meta.source.as_ref() != Some(source)
        {
            entry.meta.source = Some(source.clone());
            if entry.operation == Operation::Unchanged
                && entry.record == RecordChange::Keep
                && let Some(record) = records.get(&entry.name)
            {
                entry.record = RecordChange::Set(Box::new(record.clone()));
            }
            if let RecordChange::Set(record) = &mut entry.record {
                record.meta.clone_from(&entry.meta);
            }
        }
        if let Some(take) = bound.and_then(|bound| bound.get(&entry.name)) {
            entry.meta.adopted_from = Some(take.adopted_from.clone());
            entry.meta.replaced_fields.clone_from(&take.replaced_fields);
            entry.meta.replaced_fields.sort();
            if let RecordChange::Set(record) = &mut entry.record {
                record.meta.clone_from(&entry.meta);
            }
        }
    }
    match planned.status {
        PlanStatus::Ready => {}
        PlanStatus::LocationChanged => report.status = HarnessStatus::LocationChanged,
        PlanStatus::UnsupportedRoot => {
            report.status = HarnessStatus::Unsupported;
            report
                .notices
                .push(adapter.texts().unsupported_root.to_owned());
        }
    }
    for old in &planned.relocated_from {
        report.notices.push(format!(
            "relocated from {}: that file still contains {}, and dalo mcp no longer owns them",
            old.to_string_lossy(),
            adapter.texts().relocated_leftover
        ));
    }
    for entry in &planned.entries {
        let managed = entry.desired || entry.owned_hash.is_some();
        if let (true, Some(projects)) = (managed, read.shadowed.get(&entry.name)) {
            for project in projects {
                report.notices.push(format!(
                    "`{}` is shadowed by a local-scope entry in the project {project}; the harness uses that entry there",
                    entry.name
                ));
            }
        }
    }
    let dry_run = context.lock.is_none();
    if let Some(rules) = &mut rule_sync {
        rules.plan(
            &mut planned,
            state,
            &desired,
            &context.options.take_over,
            context.options.relocate,
            dry_run,
        );
        if let Some(lock) = context.lock {
            let exec = Exec {
                paths: context.paths,
                lock,
                hooks: &context.options.hooks.rules,
            };
            rules.tighten(&exec, state)?;
        }
        rules.hold_back(&mut planned);
    }
    let key = |name: &str| RecordKey {
        harness,
        scope,
        name: name.to_owned(),
    };
    for entry in &planned.entries {
        match &entry.record {
            RecordChange::Keep => {}
            RecordChange::Set(record) => {
                state.records.insert(key(&entry.name), (**record).clone());
            }
            RecordChange::Drop => {
                state.records.remove(&key(&entry.name));
            }
        }
    }
    let ops: Vec<WriteOp> = planned
        .entries
        .iter()
        .filter_map(|entry| {
            Some(WriteOp {
                name: entry.name.clone(),
                kind: entry.write?,
                rendered: entry.rendered.clone(),
                rollback: entry.previous.as_ref().is_some_and(|hashes| hashes.written),
            })
        })
        .collect();
    if adapter.apply_mode() == ApplyMode::HarnessCli && !location.binary_found {
        report.notices.push(
            "the harness CLI is not on PATH; dalo mcp writes this harness only through it"
                .to_owned(),
        );
    }
    let mut write_outcome = if dry_run {
        Outcome::Planned
    } else {
        Outcome::Applied
    };
    let mut results: BTreeMap<String, EntryResult> = BTreeMap::new();
    // The journal persists `pending` records, so after a write attempt the
    // final state is saved even when it equals the state before the run.
    let attempted = context.lock.is_some() && !ops.is_empty();
    if let (Some(lock), false) = (context.lock, ops.is_empty()) {
        let mut journal = StateJournal {
            state,
            paths: context.paths,
            lock,
            harness,
            scope,
            file: &location.file,
            planned: &planned.entries,
            warnings,
        };
        let process_env = |name: &str| std::env::var_os(name);
        let ctx = ApplyContext {
            env: context.env,
            runner: &ProcessRunner::default(),
            neutral_dir: &context.paths.root,
            var: context.options.var.unwrap_or(&process_env),
        };
        let applied = adapter.apply(
            &ctx,
            &read,
            &HarnessPlan { ops },
            &mut journal,
            &context.options.hooks.adapter,
        );
        match applied {
            Ok(result) => {
                if let Some(hook) = context.options.hooks.before_promote {
                    hook()?;
                }
                report.created = result.created;
                warnings.extend(result.warnings.iter().map(ToString::to_string));
                let mut unsettled = false;
                for entry in result.entries {
                    match entry.outcome {
                        EntryOutcome::Applied => {
                            promote(state, key(&entry.name), &location.file, &planned, &entry);
                        }
                        // Nothing was journaled for a skipped entry.
                        EntryOutcome::Drift => {}
                        _ => unsettled = true,
                    }
                    results.insert(entry.name.clone(), entry);
                }
                if unsettled {
                    // A harness-CLI write that failed, was rolled back or
                    // lost its entry: settle its intent against the file.
                    // An unreadable file keeps it pending.
                    if let Ok(reread) = adapter.read(&location) {
                        settle_pending(state, harness, scope, &reread, only);
                    }
                }
            }
            Err(error) => {
                write_outcome = Outcome::Failed;
                // Settle the intents against what is on disk now: a failed
                // persist or a restored file reverts to the previous owned
                // records; an unreadable file keeps them pending.
                if let Ok(reread) = adapter.read(&location) {
                    settle_pending(state, harness, scope, &reread, only);
                }
                report = report.failed(error);
            }
        }
    }
    if let (Some(rules), Some(lock)) = (&mut rule_sync, context.lock) {
        let exec = Exec {
            paths: context.paths,
            lock,
            hooks: &context.options.hooks.rules,
        };
        rules.loosen(&exec, state, &planned, &results)?;
    }
    let rules_wrote = rule_sync.as_ref().is_some_and(|rules| rules.wrote);
    if let Some(rules) = &rule_sync {
        report.notices.extend(rules.harness_notices());
        warnings.extend(rules.warnings.iter().cloned());
    }
    if let (true, Some(lock)) = (attempted || rules_wrote || *state != before, context.lock) {
        let warning = state::save(context.paths, lock, state)?;
        warnings.extend(warning.map(|warning| warning.to_string()));
    }
    let texts = adapter.texts();
    let mut worst: Option<Error> = None;
    for entry in planned.entries {
        let entry_rules = rule_sync
            .as_ref()
            .map(|rules| rules.entry(&entry.name))
            .unwrap_or_default();
        let result = results.remove(&entry.name);
        let mut operation = entry.operation;
        let mut error = None;
        let mut gaps = entry.gaps;
        let mut extra_notice = None;
        // The verified read-back of an applied write (`None` after a Remove),
        // and whether dalo mcp wrote it.
        let mut readback: Option<(Option<String>, bool)> = None;
        let mut outcome = match result {
            Some(result) => {
                gaps.extend(result.gaps);
                match result.outcome {
                    EntryOutcome::Applied => {
                        readback = Some((result.readback, true));
                        Outcome::Applied
                    }
                    EntryOutcome::Drift => {
                        operation = Operation::Drift;
                        readback = Some((entry.owned_hash.clone(), entry.owned_written));
                        Outcome::Blocked
                    }
                    EntryOutcome::Failed(failure) => {
                        error = Some(failure);
                        Outcome::Failed
                    }
                    EntryOutcome::RolledBack(failure) => {
                        error = Some(failure);
                        extra_notice = Some(
                            "the new entry could not be added; the previous entry was restored"
                                .to_owned(),
                        );
                        Outcome::RolledBack
                    }
                    EntryOutcome::Lost {
                        error: failure,
                        fields,
                    } => {
                        error = Some(failure);
                        extra_notice = Some(format!(
                            "lost: the update removed the entry and could not add it again (fields: {}); the next sync re-adds it",
                            fields.join(", ")
                        ));
                        Outcome::Lost
                    }
                }
            }
            None if entry.write.is_some() => write_outcome,
            None if entry.operation.blocks() => Outcome::Blocked,
            None if entry.operation == Operation::Held => Outcome::Kept,
            None if entry.record != RecordChange::Keep => {
                if dry_run {
                    Outcome::Planned
                } else {
                    Outcome::Recorded
                }
            }
            None => Outcome::Unchanged,
        };
        // A refused settings file blocks the entry, unless the refusal came
        // in the loosening half: the entry step ran, so the entry keeps its
        // operation and outcome and only carries the error. A failed
        // settings read or write fails it.
        if entry_rules.refused && !entry_rules.after_entry {
            operation = Operation::Blocked;
            outcome = Outcome::Blocked;
        }
        if let Some(rule_error) = entry_rules.error {
            if !entry_rules.refused
                && !matches!(
                    outcome,
                    Outcome::Failed | Outcome::RolledBack | Outcome::Lost
                )
            {
                outcome = Outcome::Failed;
            }
            // An entry error of its own (a `lost` update whose `allow`
            // removal was then refused) is the primary failure and stays;
            // the refusal shows in the rules and the notice.
            if error.is_none() {
                error = Some(rule_error);
            }
        }
        if entry.rendered.as_ref().is_some_and(|rendered| {
            rendered.local_policy
                == Some(crate::mcp::adapter::codex::ownership::LocalPolicyWrite::Disable)
        }) {
            for gap in &mut gaps {
                if gap.field == "enabled" {
                    gap.reason = match outcome {
                        Outcome::Applied => "security revocation: verified configuration disablement (enabled=false); the complete native entry and machine-local approvals are retained with a persistent reactivation block; this does not terminate running processes or sessions".to_owned(),
                        Outcome::Planned => gap.reason.clone(),
                        _ => "security revocation blocked: configuration disablement was not verified; inspect the error and retry; no running process or session has been terminated".to_owned(),
                    };
                }
            }
        }
        let (hash, written) = match (readback, outcome) {
            (Some(readback), _) => readback,
            (None, Outcome::Failed | Outcome::RolledBack | Outcome::Lost) => {
                (entry.owned_hash.clone(), entry.owned_written)
            }
            (None, _) => match &entry.record {
                RecordChange::Set(record) => (
                    record.hashes().map(|h| h.readback.clone()),
                    record.hashes().is_some_and(|h| h.written),
                ),
                RecordChange::Drop => (None, false),
                RecordChange::Keep if entry.write.is_some() => (None, false),
                RecordChange::Keep => (entry.owned_hash.clone(), entry.owned_written),
            },
        };
        // Only a hash dalo mcp wrote itself is shown plain; a taken-over
        // record holds a foreign entry's hash, shown keyed.
        let (hash, display_hash) = if written {
            (hash, None)
        } else {
            let keyed = hash.and_then(|hash| context.key.map(|key| key.display_hash(&hash)));
            (None, keyed)
        };
        if let Some(failure) = &error
            && worst.as_ref().is_none_or(|current| {
                report::rank(failure.exit_code()) > report::rank(current.exit_code())
            })
        {
            worst = Some(failure.clone());
        }
        let codex = harness == Harness::Codex;
        let actual = read
            .entries
            .get(&entry.name)
            .and_then(|actual| actual.value.as_ref());
        let rendering = match desired.get(&entry.name) {
            Some(Desired::Render { rendered, .. }) => Some(rendered),
            _ => None,
        };
        let local = entry.meta.policy_ownership
            == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local;
        let local_policy = if local {
            actual
                .and_then(|raw| crate::mcp::redact::LocalPolicyObservation::of(raw.value(), "user"))
        } else {
            None
        };
        // Under a neutral `tool_policy`, `disabled_tools` carries its `deny`
        // rules and is part of the shown policy.
        let scope = context
            .resolution
            .servers
            .iter()
            .find(|server| server.name == entry.name)
            .and_then(|server| server.definition.as_ref())
            .map(crate::mcp::adapter::codex::policy::PolicyScope::of)
            .unwrap_or_default();
        let policy = (codex && !local)
            .then(|| policy::policy_changes_in(operation, actual, rendering, entry.desired, scope))
            .flatten();
        let drift_policy = report::DriftPolicy {
            changes: policy.as_ref(),
            only: codex
                && !local
                && operation == Operation::Drift
                && entry.desired
                && policy::policy_only_drift_in(adapter, actual, rendering, scope),
            // Any mode the entry carries, valid or not: Codex applies an
            // unsafe tool name's mode too, and `unmanage` keeps it.
            carried: codex
                && actual.is_some_and(|actual| {
                    actual
                        .value()
                        .as_object()
                        .is_some_and(crate::mcp::adapter::codex::policy::carries_mode)
                }),
        };
        let notice = if entry_rules.refused && !entry_rules.after_entry {
            Some(
                "the Claude Code user settings file is refused; the permission rules of this entry wait until it is fixed"
                    .to_owned(),
            )
        } else {
            report::notice(
                operation,
                &entry.name,
                harness,
                texts,
                entry.taken_over,
                entry.desired,
                drift_policy,
                &context.options.recovery,
            )
        };
        // The command that resolves a blocking binding gap, on the
        // binding's own target in the user's store.
        let lookup = BindingLookup::new(context.bindings, context.paths);
        let binding_hint = binding::gap_hint(
            &gaps,
            &entry.name,
            lookup.target_id(harness),
            || {
                lookup.get(&entry.name, harness).map_or(
                    binding::RebindHelper::Explicit { args: 0 },
                    |bound| {
                        binding::RebindHelper::for_binding(
                            binding::capture::target_holds_bound_helper(
                                context.paths,
                                context.env,
                                lookup.target_id(harness),
                                bound,
                            ),
                            bound,
                        )
                    },
                )
            },
            &context.options.recovery,
        );
        // The login a replaced OAuth entry needs again, in the same way.
        let relogin_hint = gaps
            .iter()
            .any(|gap| gap.field == "auth" && gap.reason == adapter::claude::RELOGIN)
            .then(|| {
                format!(
                    "run {} to log in again",
                    context.options.recovery.login_hint(harness, &entry.name)
                )
            });
        let notice = [notice, binding_hint, relogin_hint]
            .into_iter()
            .flatten()
            .reduce(|notice, hint| format!("{notice}; {hint}"));
        let extra_notice = match (extra_notice, entry_rules.after_entry) {
            (Some(extra), true) => Some(format!("{extra}; {REFUSED_AFTER_ENTRY}")),
            (None, true) => Some(REFUSED_AFTER_ENTRY.to_owned()),
            (extra, false) => extra,
        };
        let notice = match (notice, extra_notice) {
            (Some(notice), Some(extra)) => Some(format!("{notice}; {extra}")),
            (notice, extra) => notice.or(extra),
        };
        // Under a neutral policy: the re-render of a hand-removed `deny`,
        // and the inherited behavior of a tool that loses its last rule.
        let codex_parts: Vec<&str> = [
            (!entry.restored_denies.is_empty()).then_some(DENY_RESTORED),
            policy
                .as_ref()
                .is_some_and(|changes| {
                    scope == crate::mcp::adapter::codex::policy::PolicyScope::Neutral
                        && changes.loses_a_rule()
                })
                .then_some(CODEX_INHERITED),
        ]
        .into_iter()
        .flatten()
        .filter(|_| matches!(outcome, Outcome::Applied | Outcome::Planned))
        .collect();
        let notice = if codex_parts.is_empty() {
            notice
        } else {
            let parts = codex_parts.join("; ");
            Some(match notice {
                Some(notice) => format!("{notice}; {parts}"),
                None => parts,
            })
        };
        let notice = if local {
            let summary = local_policy.as_ref().map(|policy| policy.text()).unwrap_or_else(|| "approval ownership=local; hashes and drift cover the managed connection only; machine-local approvals are not stored, shared, or applied to Claude Code".to_owned());
            let summary = if operation == Operation::Drift {
                format!(
                    "connection drift: {summary}; an explicit --take-over accepts the connection only and preserves local approvals"
                )
            } else {
                summary
            };
            Some(match notice {
                Some(notice) => format!("{notice}; {summary}"),
                None => summary,
            })
        } else {
            notice
        };
        let widening = widening(
            context,
            harness,
            &entry.name,
            desired.get(&entry.name),
            WideningSignal {
                rules: entry_rules.changes.as_ref().is_some_and(|changes| {
                    changes.rules.iter().any(|rule| {
                        matches!(rule.change, RuleChangeKind::Add | RuleChangeKind::ReAdd)
                            && matches!(rule.outcome, RuleOutcome::Applied | RuleOutcome::Planned)
                    })
                }),
                entry: entry.write.is_some()
                    && matches!(outcome, Outcome::Applied | Outcome::Planned),
            },
        );
        let notice = if entry_rules.notice.is_empty() {
            notice
        } else {
            let parts = entry_rules.notice.join("; ");
            Some(match notice {
                Some(notice) => format!("{notice}; {parts}"),
                None => parts,
            })
        };
        report.entries.push(report::EntryReport {
            policy_ownership: codex.then_some(entry.meta.policy_ownership),
            local_policy,
            revocation_blocked: entry.meta.revocation_blocked,
            notice,
            name: entry.name,
            operation,
            outcome,
            gaps,
            reason: entry.reason,
            hash,
            display_hash,
            error,
            policy,
            rules: entry_rules.changes,
            widening,
        });
    }
    if let (None, Some(worst)) = (&report.error, worst) {
        report = report.failed(worst);
    }
    Ok(report)
}

/// Whether the Claude Code target of a run receives or holds permission-rule
/// records: a server in scope with a `tool_policy` that reaches Claude Code
/// is selected for it, or the target holds rule records of a server in
/// scope.
fn receives_rules(resolution: &Resolution, state: &State, options: &SyncOptions<'_>) -> bool {
    let in_scope = |name: &str| options.only.is_empty() || options.only.contains(name);
    state.rules.keys().any(|key| in_scope(key.server()))
        || resolution.servers.iter().any(|server| {
            server.harnesses.contains(Harness::Claude)
                && in_scope(&server.name)
                && server
                    .definition
                    .as_ref()
                    .and_then(|definition| definition.tool_policy.as_ref())
                    .is_some_and(|policy| policy.reaches(Harness::Claude))
        })
}

/// What an entry of this run applies, for its `widening`.
struct WideningSignal {
    /// A Claude Code rule is added or re-added (applied or planned).
    rules: bool,
    /// The entry is written (applied or planned).
    entry: bool,
}

/// The `widening` of an entry ([`Baseline::widening`]): only when the
/// server's `tool_policy` reaches the harness and this run applies it: a
/// Claude Code rule, or a written Codex entry, which carries the rendered
/// policy.
fn widening(
    context: &Context<'_>,
    harness: Harness,
    name: &str,
    desired: Option<&Desired>,
    signal: WideningSignal,
) -> Option<super::rule_changes::Widening> {
    let Some(Desired::Render {
        definition_hash, ..
    }) = desired
    else {
        return None;
    };
    let reaches = context
        .resolution
        .servers
        .iter()
        .find(|server| server.name == name)
        .and_then(|server| server.definition.as_ref())
        .and_then(|definition| definition.tool_policy.as_ref())
        .is_some_and(|policy| policy.reaches(harness));
    let applies = match harness {
        Harness::Claude => signal.rules,
        Harness::Codex => signal.entry,
        Harness::Antigravity => false,
    };
    if !reaches || !applies {
        return None;
    }
    let target = context
        .paths
        .target
        .as_ref()
        .map_or(crate::mcp::target::default_id(harness), |target| {
            target.id.as_str()
        });
    context
        .baseline
        .widening(harness, target, name, definition_hash)
}

/// Promotes the record of an applied write: owned with the planned hashes
/// and the verified read-back hash, written by dalo-mcp, keeping the planned
/// provenance and history (a `vanished` re-add counts in it); or dropped
/// after a Remove.
fn promote(
    state: &mut State,
    key: RecordKey,
    file: &Path,
    planned: &super::Planned,
    entry: &EntryResult,
) {
    let planned_entry = planned.entries.iter().find(|p| p.name == entry.name);
    match (&entry.readback, planned_entry) {
        (Some(readback), Some(planned_entry)) => {
            let hashes = Hashes {
                sent: planned_entry
                    .rendered
                    .as_ref()
                    .map(|rendered| rendered.sent_hash.clone())
                    .unwrap_or_default(),
                readback: readback.clone(),
                definition_hash: planned_entry.definition_hash.clone().unwrap_or_default(),
                written: true,
            };
            let mut meta = planned_entry.meta.clone();
            if planned_entry.operation == Operation::Vanished {
                meta.count_vanish();
            }
            state
                .records
                .insert(key, Record::owned_with(file.to_path_buf(), hashes, meta));
        }
        _ => {
            state.records.remove(&key);
        }
    }
}

/// Runs `sync`. A global error (store, lock, config, state, unknown
/// take-over) aborts before any harness is touched and is returned as `Err`.
/// Otherwise the report carries every harness, and the error, if any, is
/// the aggregate one: the highest-priority harness code, in the order 3, 4,
/// 1, 0.
pub fn sync(
    paths: &StorePaths,
    env: &Environment,
    options: &SyncOptions<'_>,
    warnings: &mut Vec<String>,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    let lock = if options.dry_run {
        None
    } else {
        Some(paths.acquire_lock()?)
    };
    run(paths, env, lock.as_ref(), options, warnings)
}

/// Runs `sync` under a store lock the caller holds, so a command can write
/// the store and sync in one locked run (a second lock in the same process
/// would fail with `store-locked`). `options.dry_run` must be `false`; the
/// run writes. Errors and the report are those of [`sync`].
pub fn sync_under_lock(
    paths: &StorePaths,
    env: &Environment,
    lock: &StoreLock,
    options: &SyncOptions<'_>,
    warnings: &mut Vec<String>,
) -> Result<(Report, Option<Error>)> {
    debug_assert!(!options.dry_run, "a locked sync writes");
    run(paths, env, Some(lock), options, warnings)
}

fn run(
    paths: &StorePaths,
    env: &Environment,
    lock: Option<&StoreLock>,
    options: &SyncOptions<'_>,
    warnings: &mut Vec<String>,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    let mut registry = Registry::load(paths)?;
    let target_id = paths.target.as_ref().map(|target| target.id.as_str());
    let full = TargetState::load(paths, &registry)?;
    let mut state = full.view(target_id);
    let mut config = registry.view(target_id)?;
    inherited::extend(paths, &mut config)?;
    let approvals = approval::load(paths)?;
    let mut snapshots = load_snapshots(paths, &config);
    let changed = remember_inherited_choices(&mut config, &snapshots, &full, true, |selection| {
        (options.only.is_empty() || options.only.contains(&selection.server))
            && (options.harnesses.is_empty()
                || options
                    .harnesses
                    .iter()
                    .any(|harness| selection.harnesses.contains(*harness)))
    });
    if changed && lock.is_some() {
        registry.update(target_id, &config)?;
        warnings.extend(
            store::write_atomic(&paths.config, registry.render().as_bytes())?
                .map(|warning| warning.to_string()),
        );
    }
    let resolution = resolve_snapshots(&mut snapshots, &config, &config.selections, &approvals);
    if !options.dry_run {
        super::release::guard(paths, &options.only, &options.harnesses)?;
    }
    paths.check_target_destinations()?;
    if lock.is_some() {
        crate::mcp::target::validate(paths)?;
    }
    // Every mutating command creates a missing display-hash key; a dry run
    // only reads it.
    let key = match lock {
        Some(lock) => {
            let (key, _, warning) = hashkey::ensure(paths, lock)?;
            warnings.extend(warning.map(|warning| warning.to_string()));
            Some(key)
        }
        None => match hashkey::load(paths) {
            Ok(key) => key,
            Err(error) => {
                warnings.push(format!("no display hashes: {}", error.message()));
                None
            }
        },
    };
    for name in &options.take_over {
        let known =
            config.selection(name).is_some() || state.records.keys().any(|key| &key.name == name);
        if !known {
            let records = state.records.keys().map(|key| &key.name);
            let selections = config.selections.iter().map(|selection| &selection.server);
            return Err(Error::UnknownTakeOver {
                name: name.clone(),
                suggestions: suggest(name, records.chain(selections)),
            });
        }
    }
    let baseline = Baseline::load(paths)?;
    // Read once, before any harness is touched: a corrupt file stops the run.
    let bindings = binding::load(paths)?;
    let claude_in_scope = paths.accepts(Harness::Claude)
        && (options.harnesses.is_empty() || options.harnesses.contains(&Harness::Claude));
    if claude_in_scope && receives_rules(&resolution, &state, options) {
        // Before any write of any harness of this run.
        crate::mcp::target::check_settings_destination(paths, env)?;
    }
    let context = Context {
        paths,
        env,
        lock,
        options,
        resolution: &resolution,
        key: key.as_ref(),
        baseline: &baseline,
        bindings: &bindings,
    };
    let mut reports = Vec::new();
    for adapter in adapter::registry() {
        if !paths.accepts(adapter.harness())
            || (!options.harnesses.is_empty() && !options.harnesses.contains(&adapter.harness()))
        {
            continue;
        }
        for scope in adapter.write_scopes() {
            reports.push(sync_harness(
                &context, *adapter, *scope, &mut state, warnings,
            )?);
        }
    }
    let dry_run = lock.is_none();
    let error = report::aggregate_error(&reports);
    let (data, text) = report::render(&reports, &paths.root.to_string_lossy(), dry_run);
    let problems = resolution
        .problems
        .into_iter()
        .filter(|problem| {
            options.only.is_empty()
                || problem
                    .server
                    .as_ref()
                    .is_none_or(|server| options.only.contains(server))
        })
        .collect();
    Ok((
        Report {
            data,
            problems,
            text,
        },
        error,
    ))
}
