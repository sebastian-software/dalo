//! `dalo mcp uninstall`: stop managing every harness entry, remove the ones
//! dalo mcp created, and with `--purge` delete the store.
//!
//! Without `--apply` it is a read-only preview (no lock, no writes);
//! `--apply --dry-run` equals the preview. Every record is planned the way
//! a sync plans an entry that is no longer desired (see
//! `sync::plan_location`), after `pending` records are settled like sync
//! settles them, and gets one action:
//!
//! | Action | When | Effect |
//! |---|---|---|
//! | `remove` | dalo mcp created the entry (`written`, not adopted) and it is unchanged | removed through a scoped sync (Remove) under the lock |
//! | `release` | the entry was adopted, or taken over without a write | ownership dropped as by `unmanage`; nothing is written |
//! | `forget` | the entry is gone | the record is dropped |
//! | `drifted` | changed outside dalo mcp | left; the record is kept unless `--purge` |
//! | `location_changed` | recorded for another file | left; blocks `--purge` |
//! | `unsupported` | written in a style dalo mcp does not edit | left; the record is kept unless `--purge` |
//!
//! Selections lose the harnesses of removed, released and forgotten
//! entries; selections of entries left behind are kept. A Claude Code
//! harness with removals and no `claude` on `PATH` fails with
//! `harness_cli_not_found` (exit 4), removes nothing and blocks `--purge`.
//!
//! **Permission rules**. The owned Claude Code permission rules
//! of every server whose Claude Code entry is removed, released or
//! forgotten, and of every server that holds rule records without an entry
//! record, are removed through the same scoped sync as the removals, in its
//! write order (an owned `allow` before the entry step, `deny` / `ask` after
//! it); such a server also leaves its Claude Code selection. Manual rules are
//! never removed. The rules of an entry that is left stay frozen with it. The
//! entry notices (and a harness notice for servers without an entry record)
//! state that removed rules fall back to Claude Code's own prompting; the
//! `sync` document carries each rule in `permission_rule_changes`.
//!
//! `--purge` is refused up front (`target-purge-blocked`, see
//! [`purge::guard`]) while a named target holds selections or records or any
//! target holds rule records; the check runs under the store lock before
//! anything is written. Run `uninstall --apply` first: rule records that
//! remain after it, for example behind a refused settings file, keep
//! blocking the purge.
//!
//! `--purge` (only when nothing blocks it) deletes the known store entries
//! ([`crate::mcp::store::KNOWN_ENTRIES`], `.hash-key` included) inside the resolved store root
//! and then the root itself when it is empty. It never follows a symlink
//! inside the store, and registered sources live outside the store. The CLI
//! refuses a symlinked store root before any command runs. `sources/` (the
//! per-source records of inherited sources, which also hold their hold
//! anchors) is deleted with the store; a `local/` that is a Git repository blocks the purge
//! (`local_is_git`) unless `--include-local-repo` is given. The error
//! precedence is 3, 4, 1, 0, as for `sync`.

mod purge;
mod render;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::mcp::adapter::{self, Adapter, ApplyMode, Scope};
use crate::mcp::approval;
use crate::mcp::config::Harness;
use crate::mcp::error::{Error, Result};
use crate::mcp::hashkey;
use crate::mcp::next::Recovery;
use crate::mcp::output::Report;
use crate::mcp::state::{self, Record, RecordKey, ReplacedField, State};
use crate::mcp::store::{Environment, StoreLock, StorePaths};
use crate::mcp::sync::{
    CLAUDE_INHERITED, LocationPlan, Operation, PlanStatus, SyncOptions, plan_location, rank,
    release_selections_under_lock, release_under_lock, sync_under_lock,
};
use purge::PurgePlan;

/// What uninstall does with an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Remove the entry dalo mcp created.
    Remove,
    /// Drop ownership; the entry stays.
    Release,
    /// The entry is gone; drop the record.
    Forget,
    /// Changed outside dalo-mcp; left.
    Drifted,
    /// Recorded for another file; left.
    LocationChanged,
    /// Written in a style dalo mcp does not edit; left.
    Unsupported,
}

impl Action {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Remove => "remove",
            Action::Release => "release",
            Action::Forget => "forget",
            Action::Drifted => "drifted",
            Action::LocationChanged => "location_changed",
            Action::Unsupported => "unsupported",
        }
    }

    /// Whether the entry is left in the harness with its record.
    pub fn leaves(self) -> bool {
        matches!(
            self,
            Action::Drifted | Action::LocationChanged | Action::Unsupported
        )
    }
}

/// What happened to an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A preview: it would happen.
    Planned,
    /// It happened.
    Applied,
    /// The removal failed (see the harness error and the `sync` document),
    /// or the step that removes or releases the entry stopped at an error
    /// (see the apply error): it may be partly done.
    Failed,
    /// The entry and its record are left.
    Left,
}

impl Outcome {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Planned => "planned",
            Outcome::Applied => "applied",
            Outcome::Failed => "failed",
            Outcome::Left => "left",
        }
    }
}

/// One recorded entry.
#[derive(Debug, Clone)]
pub struct EntryUninstall {
    /// The entry name.
    pub name: String,
    /// The action.
    pub action: Action,
    /// The outcome.
    pub outcome: Outcome,
    /// `<harness>:<scope>` of an adopted entry.
    pub adopted_from: Option<String>,
    /// The fields whose literals adoption replaced: the variables a
    /// released entry still reads.
    pub replaced_fields: Vec<ReplacedField>,
    /// What it means for the user.
    pub notice: String,
}

/// The status of a harness location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationState {
    /// Read and planned.
    Ready,
    /// Neither the harness file nor its binary exists.
    NotPresent,
    /// The location could not be resolved or read, or its CLI is missing.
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
            LocationState::Ready => "ready",
            LocationState::NotPresent => "not_present",
            LocationState::Failed => "failed",
            LocationState::LocationChanged => "location_changed",
            LocationState::Unsupported => "unsupported",
        }
    }
}

/// One harness location.
#[derive(Debug, Clone)]
pub struct HarnessUninstall {
    /// The harness.
    pub harness: Harness,
    /// The scope.
    pub scope: Scope,
    /// The harness file, when resolved.
    pub file: Option<PathBuf>,
    /// The status.
    pub state: LocationState,
    /// The harness error.
    pub error: Option<Error>,
    /// Location-level notices.
    pub notices: Vec<String>,
    /// The recorded entries, sorted by name.
    pub entries: Vec<EntryUninstall>,
}

/// Why `--purge` is blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    /// A record is for another harness file.
    LocationChanged,
    /// A harness CLI that removals need is missing.
    HarnessCliNotFound,
    /// A harness failed, or a removal failed.
    HarnessFailed,
    /// `local/` is a Git repository and `--include-local-repo` is missing.
    LocalIsGit,
}

impl BlockReason {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            BlockReason::LocationChanged => "location_changed",
            BlockReason::HarnessCliNotFound => "harness_cli_not_found",
            BlockReason::HarnessFailed => "harness_failed",
            BlockReason::LocalIsGit => "local_is_git",
        }
    }
}

/// The whole uninstall.
#[derive(Debug, Clone)]
pub struct Uninstall {
    /// The store root.
    pub store: PathBuf,
    /// Whether `--apply` was given.
    pub apply: bool,
    /// Whether nothing was written (a preview).
    pub dry_run: bool,
    /// The harness locations, in adapter order.
    pub harnesses: Vec<HarnessUninstall>,
    /// The purge.
    pub purge: PurgePlan,
    /// The merged `sync` document of the scoped removals, after an apply
    /// with removals.
    pub sync: Option<Value>,
    /// Command-level notices.
    pub notices: Vec<String>,
}

/// The options of `uninstall`.
#[derive(Debug, Clone, Default)]
pub struct UninstallOptions {
    /// Act; without it, preview.
    pub apply: bool,
    /// With `--apply`: preview anyway.
    pub dry_run: bool,
    /// Delete the store afterwards.
    pub purge: bool,
    /// Purge a `local/` that is a Git repository.
    pub include_local_repo: bool,
    /// The store flag and target of the recovery commands of the notices.
    pub recovery: Recovery,
}

fn entry(
    name: &str,
    action: Action,
    record: &Record,
    harness: Harness,
    recovery: &Recovery,
) -> EntryUninstall {
    let mut notice = match action {
        Action::Remove => "dalo mcp created it; it is removed".to_owned(),
        Action::Release => {
            let mut notice =
                "dalo mcp drops its ownership and writes nothing; the entry stays as it is".to_owned();
            let vars: Vec<String> = record
                .meta
                .replaced_fields
                .iter()
                .map(|field| format!("{} ({})", crate::mcp::redact::safe_key(&field.var), field.field))
                .collect();
            if !vars.is_empty() {
                notice.push_str(&format!(
                    "; it reads these variables instead of the literals adoption replaced: {}",
                    vars.join(", ")
                ));
            }
            notice
        }
        Action::Forget => "the entry is gone; its record is dropped".to_owned(),
        Action::Drifted => format!(
            "changed outside Dalo MCP, so it is left and its record kept (unless --purge); run {} and uninstall again to remove it, or {} to keep it",
            recovery.hint(&format!(
                "sync --provider {} --take-over {name}",
                harness.as_str()
            )),
            recovery.hint(&format!("unmanage {name} --provider {}", harness.as_str())),
        ),
        Action::LocationChanged => format!(
            "recorded for another file, so it is left; run {} first",
            recovery.hint(&format!("sync --provider {} --relocate", harness.as_str()))
        ),
        Action::Unsupported => {
            "written in a style dalo mcp does not edit, so it is left and its record kept (unless --purge)"
                .to_owned()
        }
    };
    if record.meta.policy_ownership == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
        && action == Action::Release
    {
        notice.push_str("; LOCAL-POLICY RELEASE: the complete native entry, connection and approvals remain unchanged; the server remains configured and potentially callable; this is not server removal or security revocation");
    }
    EntryUninstall {
        name: name.to_owned(),
        action,
        outcome: if action.leaves() {
            Outcome::Left
        } else {
            Outcome::Planned
        },
        adopted_from: record.meta.adopted_from.as_ref().map(|from| from.label()),
        replaced_fields: record.meta.replaced_fields.clone(),
        notice,
    }
}

/// Plans one harness location; `state` gets the settled `pending` records
/// (reported unless this is a preview, which settles in memory only).
fn plan_harness(
    adapter: &dyn Adapter,
    env: &Environment,
    scope: Scope,
    state: &mut State,
    preview: bool,
    recovery: &Recovery,
) -> HarnessUninstall {
    let harness = adapter.harness();
    let plan = plan_location(
        adapter,
        env,
        scope,
        state,
        &BTreeMap::new(),
        &BTreeSet::new(),
    );
    let mut report = HarnessUninstall {
        harness,
        scope,
        file: None,
        state: LocationState::Ready,
        error: None,
        notices: Vec::new(),
        entries: Vec::new(),
    };
    let recorded: Vec<(String, Record)> = state
        .records
        .iter()
        .filter(|(key, _)| key.harness == harness && key.scope == scope)
        .map(|(key, record)| (key.name.clone(), record.clone()))
        .collect();
    match plan {
        LocationPlan::Failed { location, error } => {
            report.file = location.map(|location| location.file);
            report.state = LocationState::Failed;
            report.error = Some(error);
            if !recorded.is_empty() {
                report.notices.push(format!(
                    "{} record(s) are kept until the harness can be read",
                    recorded.len()
                ));
            }
        }
        LocationPlan::NotPresent { location } => {
            report.file = Some(location.file);
            report.state = LocationState::NotPresent;
            report.notices.push("harness not present".to_owned());
            report.entries = recorded
                .iter()
                .map(|(name, record)| entry(name, Action::Forget, record, harness, recovery))
                .collect();
        }
        LocationPlan::Planned {
            read,
            planned,
            records,
            notices,
        } => {
            report.file = Some(read.location.file.clone());
            if !preview {
                report.notices.extend(notices);
            }
            match planned.status {
                PlanStatus::Ready => {}
                PlanStatus::LocationChanged => report.state = LocationState::LocationChanged,
                PlanStatus::UnsupportedRoot => {
                    report.state = LocationState::Unsupported;
                    report
                        .notices
                        .push(adapter.texts().unsupported_root.to_owned());
                    report.entries = records
                        .iter()
                        .map(|(name, record)| {
                            entry(name, Action::Unsupported, record, harness, recovery)
                        })
                        .collect();
                }
            }
            for planned in &planned.entries {
                let Some(record) = records.get(&planned.name) else {
                    continue;
                };
                // dalo mcp did not create an adopted entry or one taken over
                // without a write, so it only lets go of it.
                let foreign = record.meta.policy_ownership
                    == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
                    || record.meta.adopted_from.is_some()
                    || !record.hashes().is_some_and(|hashes| hashes.written);
                let action = match planned.operation {
                    Operation::LocationChanged => Action::LocationChanged,
                    Operation::Orphaned => Action::Forget,
                    _ if foreign => Action::Release,
                    Operation::Remove => Action::Remove,
                    Operation::Drift => Action::Drifted,
                    Operation::Unsupported => Action::Unsupported,
                    // Nothing else is planned for an entry that is no
                    // longer desired; letting go never writes.
                    _ => Action::Release,
                };
                report
                    .entries
                    .push(entry(&planned.name, action, record, harness, recovery));
            }
            let removes = report
                .entries
                .iter()
                .any(|entry| entry.action == Action::Remove);
            if removes
                && adapter.apply_mode() == ApplyMode::HarnessCli
                && !read.location.binary_found
            {
                report.state = LocationState::Failed;
                report.error = Some(Error::HarnessCliNotFound {
                    harness: harness.as_str(),
                    program: adapter.program(),
                });
                for entry in &mut report.entries {
                    if entry.action == Action::Remove {
                        entry.outcome = Outcome::Left;
                    }
                }
            }
        }
    }
    if harness == Harness::Claude {
        let current = crate::mcp::adapter::claude::SettingsLocation::resolve(env)
            .ok()
            .map(|location| location.file().to_path_buf());
        rule_notices(&mut report, state, current.as_deref(), recovery);
    }
    report
}

/// States what happens to the owned permission rules of the Claude Code
/// servers: kept with an entry that is left, removed otherwise (see
/// [`rule_servers`]), with the inherited behavior. Rules recorded at a
/// settings path other than the target's current one (`current`) are never
/// removed by the uninstall: they stay frozen at the recorded path and keep
/// the purge blocked until `unmanage` releases them, and the notice says so.
fn rule_notices(
    report: &mut HarnessUninstall,
    state: &State,
    current: Option<&Path>,
    recovery: &Recovery,
) {
    let servers: BTreeSet<&str> = state.rules.keys().map(|key| key.server()).collect();
    if servers.is_empty() {
        return;
    }
    // The recorded settings paths of a server other than the current one.
    let elsewhere = |server: &str| -> Vec<String> {
        let paths: BTreeSet<&Path> = state
            .rules
            .keys()
            .filter(|key| key.server() == server && Some(key.settings.as_path()) != current)
            .map(|key| key.settings.as_path())
            .collect();
        paths
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect()
    };
    let here = |server: &str| {
        state
            .rules
            .keys()
            .any(|key| key.server() == server && Some(key.settings.as_path()) == current)
    };
    let kept = |server: &str, paths: &[String]| {
        format!(
            "its owned permission rules recorded at {} are kept: they stay frozen at the recorded path and block `uninstall --purge` until {} releases them",
            paths.join(", "),
            recovery.hint(&format!("unmanage {server} --provider claude")),
        )
    };
    for entry in &mut report.entries {
        if !servers.contains(entry.name.as_str()) {
            continue;
        }
        if entry.outcome == Outcome::Left {
            entry
                .notice
                .push_str("; its owned permission rules are kept with it");
            continue;
        }
        if here(&entry.name) {
            entry.notice.push_str(&format!(
                "; its owned permission rules are removed ({CLAUDE_INHERITED})"
            ));
        }
        let paths = elsewhere(&entry.name);
        if !paths.is_empty() {
            entry
                .notice
                .push_str(&format!("; {}", kept(&entry.name, &paths)));
        }
    }
    if report.state == LocationState::Failed && report.entries.is_empty() {
        // The records are kept until the harness can be read.
        return;
    }
    let recorded: BTreeSet<&str> = state
        .records
        .keys()
        .filter(|key| key.harness == Harness::Claude)
        .map(|key| key.name.as_str())
        .collect();
    let others: Vec<&str> = servers
        .iter()
        .copied()
        .filter(|server| !recorded.contains(server))
        .collect();
    let removed: Vec<String> = others
        .iter()
        .filter(|server| here(server))
        .map(|server| format!("`{server}`"))
        .collect();
    if !removed.is_empty() {
        report.notices.push(format!(
            "the owned permission rules of {} (no entry record) are removed ({CLAUDE_INHERITED})",
            removed.join(", ")
        ));
    }
    for server in others {
        let paths = elsewhere(server);
        if !paths.is_empty() {
            report.notices.push(format!(
                "`{server}` (no entry record): {}",
                kept(server, &paths)
            ));
        }
    }
}

/// The Claude Code servers whose owned permission rules the uninstall
/// removes besides its removals: every server with rule records and no
/// Claude Code entry record left in `state` (after the releases), that is a
/// released or forgotten entry or rule records without an entry.
fn rule_servers(state: &State) -> BTreeSet<String> {
    let recorded: BTreeSet<&str> = state
        .records
        .keys()
        .filter(|key| key.harness == Harness::Claude)
        .map(|key| key.name.as_str())
        .collect();
    state
        .rules
        .keys()
        .map(|key| key.server())
        .filter(|server| !recorded.contains(server))
        .map(str::to_owned)
        .collect()
}

fn blocked_by(harnesses: &[HarnessUninstall]) -> Vec<(BlockReason, Option<Harness>)> {
    let mut blocked = Vec::new();
    for harness in harnesses {
        if harness
            .entries
            .iter()
            .any(|entry| entry.action == Action::LocationChanged)
        {
            blocked.push((BlockReason::LocationChanged, Some(harness.harness)));
        }
        match &harness.error {
            Some(Error::HarnessCliNotFound { .. }) => {
                blocked.push((BlockReason::HarnessCliNotFound, Some(harness.harness)));
            }
            Some(_) => blocked.push((BlockReason::HarnessFailed, Some(harness.harness))),
            None => {}
        }
    }
    blocked
}

/// The aggregate error: the highest-priority code, in the order 3, 4, 1.
/// `apply_error` is an error that stopped the apply after planning (a
/// write or a reload of the store).
fn aggregate(
    uninstall: &Uninstall,
    sync_error: Option<Error>,
    purge_error: Option<Error>,
    apply_error: Option<Error>,
) -> Option<Error> {
    let left = uninstall
        .harnesses
        .iter()
        .flat_map(|harness| harness.entries.iter())
        .filter(|entry| entry.action.leaves())
        .count();
    let incomplete = (left > 0).then_some(Error::UninstallIncomplete { count: left });
    let purge = &uninstall.purge;
    let blocked = (purge.requested && !purge.blocked.is_empty()).then_some(Error::PurgeBlocked {
        count: purge.blocked.len(),
    });
    uninstall
        .harnesses
        .iter()
        .filter_map(|harness| harness.error.clone())
        .chain(sync_error)
        .chain(purge_error)
        .chain(apply_error)
        .chain(incomplete)
        .chain(blocked)
        .max_by_key(|error| rank(error.exit_code()))
}

/// Merges the `sync` documents of several scoped syncs into one: the first
/// is kept, the harnesses of every later one are appended to it.
fn merge_sync(merged: &mut Option<Value>, document: Value) {
    let Some(all) = merged else {
        *merged = Some(document);
        return;
    };
    if let (Some(all), Some(more)) = (
        all["harnesses"].as_array_mut(),
        document["harnesses"].as_array(),
    ) {
        all.extend(more.iter().cloned());
    }
}

/// Sets the outcome of every planned entry that `step` selects, by its
/// harness and action.
fn mark(
    uninstall: &mut Uninstall,
    step: impl Fn(Harness, Action) -> bool,
    outcome: impl Fn(Harness, Scope, &str) -> Outcome,
) {
    for harness in &mut uninstall.harnesses {
        let (name_of, scope) = (harness.harness, harness.scope);
        for entry in &mut harness.entries {
            if entry.outcome == Outcome::Planned && step(name_of, entry.action) {
                entry.outcome = outcome(name_of, scope, &entry.name);
            }
        }
    }
}

/// Whether `action` is one the release step carries out.
fn is_release(action: Action) -> bool {
    matches!(action, Action::Release | Action::Forget)
}

/// Applies the plan under the lock: releases, then the scoped removals,
/// then the purge.
fn apply(
    paths: &StorePaths,
    env: &Environment,
    lock: &StoreLock,
    uninstall: &mut Uninstall,
    loaded: &State,
    state: &mut State,
    warnings: &mut Vec<String>,
) -> Result<(Option<Error>, Option<Error>)> {
    let mut config = paths.load_config()?;
    let key = |harness: &HarnessUninstall, name: &str| RecordKey {
        harness: harness.harness,
        scope: harness.scope,
        name: name.to_owned(),
    };
    let released: Vec<RecordKey> = uninstall
        .harnesses
        .iter()
        .flat_map(|harness| {
            harness
                .entries
                .iter()
                .filter(|entry| matches!(entry.action, Action::Release | Action::Forget))
                .map(move |entry| key(harness, &entry.name))
        })
        .collect();
    // Each step sets the outcomes of its entries as soon as it ends, so an
    // error in a later step reports what already happened: an entry still
    // `planned` was not changed, a `failed` one was in the step that
    // stopped.
    // A failed state write changed nothing; after it the records are
    // released, so a failed config write leaves them `failed`.
    release_under_lock(paths, lock, state, &released, warnings)?;
    if let Err(error) = release_selections_under_lock(paths, lock, &mut config, &released, warnings)
    {
        mark(
            uninstall,
            |_, action| is_release(action),
            |_, _, _| Outcome::Failed,
        );
        return Err(error);
    }
    mark(
        uninstall,
        |_, action| is_release(action),
        |_, _, _| Outcome::Applied,
    );
    // The settlement of `pending` records is persisted even without a
    // release.
    if released.is_empty() && state != loaded {
        warnings.extend(state::save(paths, lock, state)?.map(|w| w.to_string()));
    }
    let mut removals: BTreeMap<Harness, BTreeSet<String>> = BTreeMap::new();
    for harness in &uninstall.harnesses {
        for entry in &harness.entries {
            if entry.action == Action::Remove && entry.outcome == Outcome::Planned {
                removals
                    .entry(harness.harness)
                    .or_default()
                    .insert(entry.name.clone());
            }
        }
    }
    // The owned permission rules of released and forgotten entries and of
    // rule records without an entry record go with the Claude Code
    // removals, through the same scoped sync.
    if paths.accepts(Harness::Claude) {
        let rules = rule_servers(state);
        if !rules.is_empty() {
            removals.entry(Harness::Claude).or_default().extend(rules);
        }
    }
    // A removed entry's harness leaves its selection first, so the scoped
    // sync plans a Remove (and the rules of a server without an entry an
    // orphaned removal); a crash in between leaves records without a
    // selection, which the next sync removes as well.
    let mut changed = false;
    for (harness, names) in &removals {
        for name in names {
            changed |= crate::mcp::sync::drop_from_selection(
                &mut config,
                name,
                &BTreeSet::from([*harness]),
            )
            .changed;
        }
    }
    // Also clear selections for harnesses that were never synced (no remaining
    // records or left-behind entries), so uninstall leaves no dormant selection
    // that the next sync would immediately re-add.
    let kept_entries: BTreeSet<(Harness, String)> = uninstall
        .harnesses
        .iter()
        .flat_map(|harness| {
            harness
                .entries
                .iter()
                .filter(|entry| {
                    !matches!(
                        entry.action,
                        Action::Remove | Action::Release | Action::Forget
                    )
                })
                .map(|entry| (harness.harness, entry.name.clone()))
        })
        .collect();
    let never_synced: Vec<(String, BTreeSet<Harness>)> = config
        .selections
        .iter()
        .filter_map(|selection| {
            let harnesses: BTreeSet<Harness> = adapter::registry()
                .iter()
                .map(|adapter| adapter.harness())
                .filter(|harness| {
                    paths.accepts(*harness)
                        && selection.harnesses.contains(*harness)
                        && !kept_entries.contains(&(*harness, selection.server.clone()))
                        && !removals
                            .get(harness)
                            .is_some_and(|names| names.contains(&selection.server))
                })
                .collect();
            (!harnesses.is_empty()).then(|| (selection.server.clone(), harnesses))
        })
        .collect();
    for (name, harnesses) in never_synced {
        changed |= crate::mcp::sync::drop_from_selection(&mut config, &name, &harnesses).changed;
    }
    if changed {
        warnings.extend(paths.save_config(lock, &config)?.map(|w| w.to_string()));
    }
    let mut sync_error: Option<Error> = None;
    for (harness, names) in &removals {
        let options = SyncOptions {
            harnesses: BTreeSet::from([*harness]),
            only: names.clone(),
            ..SyncOptions::default()
        };
        let removes = |of: Harness, action: Action| of == *harness && action == Action::Remove;
        // The removals of this harness, and the state they left: a removed
        // entry has no record any more.
        let after = match sync_under_lock(paths, env, lock, &options, warnings) {
            Ok((report, error)) => {
                merge_sync(&mut uninstall.sync, report.data);
                if let Some(error) = error
                    && sync_error
                        .as_ref()
                        .is_none_or(|current| rank(error.exit_code()) > rank(current.exit_code()))
                {
                    sync_error = Some(error);
                }
                state::load(paths)
            }
            Err(error) => Err(error),
        };
        let after = match after {
            Ok(after) => after,
            Err(error) => {
                mark(uninstall, removes, |_, _, _| Outcome::Failed);
                return Err(error);
            }
        };
        mark(uninstall, removes, |of, scope, name| {
            let key = RecordKey {
                harness: of,
                scope,
                name: name.to_owned(),
            };
            if after.records.contains_key(&key) {
                Outcome::Failed
            } else {
                Outcome::Applied
            }
        });
    }
    let failed_removal = uninstall
        .harnesses
        .iter()
        .flat_map(|harness| harness.entries.iter())
        .any(|entry| entry.action == Action::Remove && entry.outcome == Outcome::Failed);
    if failed_removal || sync_error.is_some() {
        uninstall.purge.block(BlockReason::HarnessFailed, None);
    }
    let mut purge_error = None;
    if uninstall.purge.requested && uninstall.purge.blocked.is_empty() {
        match uninstall.purge.run() {
            Ok(()) => {}
            Err(error) => purge_error = Some(error),
        }
    }
    Ok((sync_error, purge_error))
}

/// Runs `uninstall`.
pub fn uninstall(
    paths: &StorePaths,
    env: &Environment,
    options: &UninstallOptions,
    warnings: &mut Vec<String>,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    let preview = !options.apply || options.dry_run;
    let lock = if preview {
        None
    } else {
        Some(paths.acquire_lock()?)
    };
    if options.purge {
        purge::guard(paths)?;
    }
    if !preview {
        crate::mcp::sync::release::guard(paths, &BTreeSet::new(), &BTreeSet::new())?;
    }
    let loaded = state::load(paths)?;
    paths.load_config()?;
    // The scoped `sync` of the removals reads these; a corrupt one must
    // stop the command before the releases are written.
    approval::load(paths)?;
    if let Some(lock) = &lock {
        warnings.extend(hashkey::ensure_under_lock(paths, lock)?.map(|w| w.to_string()));
    }
    let mut state = loaded.clone();
    let mut harnesses = Vec::new();
    let recovery = &options.recovery;
    for adapter in adapter::registry() {
        if !paths.accepts(adapter.harness()) {
            continue;
        }
        for scope in adapter.write_scopes() {
            harnesses.push(plan_harness(
                *adapter, env, *scope, &mut state, preview, recovery,
            ));
        }
    }
    let mut purge = PurgePlan::new(paths, options.purge, options.include_local_repo);
    for (reason, harness) in blocked_by(&harnesses) {
        purge.block(reason, harness);
    }
    if let Some(warning) = purge.local_repo_warning(preview) {
        warnings.push(warning);
    }
    let mut uninstall = Uninstall {
        store: paths.root.clone(),
        apply: options.apply,
        dry_run: preview,
        harnesses,
        purge,
        sync: None,
        notices: Vec::new(),
    };
    let (sync_error, purge_error, apply_error) = match &lock {
        Some(lock) => match apply(
            paths,
            env,
            lock,
            &mut uninstall,
            &loaded,
            &mut state,
            warnings,
        ) {
            Ok((sync_error, purge_error)) => (sync_error, purge_error, None),
            // The plan is reported with the error: entries whose outcome is
            // still `planned` were not changed, entries `failed` were in the
            // step that stopped, and the purge did not run.
            Err(error) => {
                uninstall.notices.push(
                    "the apply stopped at an error; entries still `planned` were not changed, entries `failed` may be partly done, and the purge did not run".to_owned(),
                );
                (None, None, Some(error))
            }
        },
        None => (None, None, None),
    };
    drop(lock);
    if paths.target.is_none() {
        let named = purge::named_targets_with_state(paths);
        if !named.is_empty() {
            let store = recovery.untargeted();
            uninstall.notices.push(format!(
                "Named targets still hold selections or records ({}); run {} or {}.",
                named.join(", "),
                store.hint("uninstall --apply --target <id>"),
                store.hint("uninstall --all-targets --apply"),
            ));
        }
    }
    if preview {
        uninstall.notices.push(if options.apply {
            "Dry run: nothing was written.".to_owned()
        } else {
            // The preview's own scope: its target and its purge flags.
            let mut words = "uninstall".to_owned();
            if options.purge {
                words.push_str(" --purge");
            }
            if options.include_local_repo {
                words.push_str(" --include-local-repo");
            }
            words.push_str(" --apply");
            format!(
                "Preview: nothing was written; run {} to uninstall.",
                recovery.hint(&words)
            )
        });
    }
    let error = aggregate(&uninstall, sync_error, purge_error, apply_error);
    Ok((
        Report::new(render::json(&uninstall), render::text(&uninstall)),
        error,
    ))
}
