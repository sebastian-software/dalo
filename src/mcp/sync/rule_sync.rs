//! The permission-rule part of a Claude Code sync: the
//! owned `permissions.allow` / `ask` / `deny` rules of the target's user
//! `settings.json` follow the Claude Code entries.
//!
//! One run per Claude Code target ([`RuleSync`]):
//!
//! 1. [`RuleSync::start`] reads the settings file (only when a server in
//!    scope has a `tool_policy` that reaches Claude Code, or the target
//!    holds rule records for it, so a setup without a policy never reads
//!    it) and settles the `pending` rule records against the occurrence
//!    counts (`state::rule::settle_rule`).
//! 2. [`RuleSync::plan`] plans every server's rules from its entry's
//!    operation (`rules::plan_rules`). A refused settings file blocks every
//!    entry with a policy or rule records (`claude-settings-refused`).
//! 3. [`RuleSync::tighten`], before the entry step: the tightening half
//!    (add `deny` / `ask`, remove `allow`), journaled first.
//! 4. The executor runs the entry step through the adapter, with its
//!    verification, for the entries this module did not stop.
//! 5. [`RuleSync::loosen`], for each entry whose entry step verified or
//!    needed no CLI call: the loosening half (remove `deny` / `ask`, add
//!    `allow`); for an update that ended `lost`, the owned `allow` is
//!    removed instead. A refusal here comes after the entry step: the entry
//!    keeps its operation and outcome, only the rules not written are
//!    `blocked`, and the entry still carries `claude-settings-refused`.
//!
//! **Journal.** Before each persist, every rule of the write gets a
//! `pending` record (`op`, `prior_count` = the occurrences counted in a
//! fresh read, `inserted_array` decided from that read), and `state.toml`
//! is saved. After the persist the file is read again and every journaled
//! record is settled against the new count; an unreadable file leaves them
//! pending for the next sync. A refused write wrote nothing, so the journal
//! is reverted. A take-over of an identical manual rule records it owned
//! without a write and without a `pending` record (a pending add with
//! `prior_count` = the current count would be dropped by settling); it is
//! recorded with the journal of its half, so a refusal of that write
//! reverts it too and reports it `blocked`.
//!
//! **Invariants**, at every point of failure: no effective owned `allow`
//! without its owned entry (an `allow` is added only after the entry step
//! verified, and removed before the entry is removed); no owned entry
//! without its owned `deny` / `ask` (they are added before the entry step,
//! and removed only after the entry's removal verified). One exception is
//! outside dalo-mcp's control: when an update ends `lost` and the settings
//! file refuses the removal of its owned `allow`, that `allow` stays until
//! the next sync, which re-adds the entry first (as `vanished`).
//!
//! **Recorded settings path.** Rules recorded for another settings path than
//! the target resolves to now (after `CLAUDE_CONFIG_DIR` changed, or after
//! `target set-path`) are frozen without `--relocate`, whatever the entry
//! operation: no loosening and no new rules. A lost owned `deny` / `ask` is
//! still re-added there, for every entry that is not
//! being removed (`remove`, `orphaned`), so an owned entry never runs without
//! them. The location of that write comes from [`SettingsLocation::resolve`]
//! as well, for an environment whose `CLAUDE_CONFIG_DIR` is the recorded
//! path's directory, and only when the recorded path is absolute, is named
//! `settings.json` and resolves to itself ([`recorded_location`]); every
//! refusal of the writer applies there, and only that re-add is written.
//! A server whose records span several settings paths, or a recorded path
//! that fails these checks, stays frozen without a read. A recorded config
//! root (the recorded path's directory) that no longer exists is never
//! created again: the rules stay frozen without a write, and a harness
//! notice points to `sync --relocate` and `unmanage`; a missing file in an
//! existing root is still re-added. With `--relocate`, dalo mcp releases the
//! records of the old path, as it does for relocated entries (a harness
//! notice names every rule left behind; a dry run says it would), and writes
//! the rules at the new path.
//!
//! **Refusals.** A refused current settings file blocks every server it
//! plans with a policy or rule records, and the report names that file,
//! also for a server whose rules are recorded at another path.
//!
//!
//! **Conflicts** (reported only, never blocking, see `conflicts`): for
//! every server it plans, the settings file its rules are read from and the
//! working directory's trusted project settings ([`ProjectRules`], read once
//! in [`RuleSync::start`]). A project settings file that exists but cannot
//! be read is named in a harness notice.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::conflicts::{claude_rules, conflicts_of};
use super::rule_changes::{
    LIMITATION_NOTICE, RESTART_NOTICE, RuleChangeKind, RuleChanges, RuleConflict, RuleOutcome,
};
use super::rules::{self, PlannedRule, RuleAction, RuleInput, RuleMode};
use super::{Desired, Operation, PlanStatus, Planned, PlannedEntry, RecordChange};
use crate::mcp::adapter::claude::{
    EditSet, PermissionsError, Presence, ProjectRules, Refusal, RuleArray, SettingsLocation,
    apply_rules, read_presence,
};
use crate::mcp::adapter::{EntryOutcome, EntryResult, Hooks};
use crate::mcp::config::Harness;
use crate::mcp::error::{Error, Result};
use crate::mcp::next::Recovery;
use crate::mcp::resolver::{Resolution, Status};
use crate::mcp::state::rule::{RuleKey, RuleOp, RuleRecord, RuleState, settle_rule};
use crate::mcp::state::{self, Settled, State};
use crate::mcp::store::{Environment, StoreLock, StorePaths, StoreWarning};

/// The half of the rule write order a seam belongs to.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleHalf {
    /// Before the entry step: add `deny` / `ask`, remove `allow`.
    Tightening,
    /// After the entry step: remove `deny` / `ask`, add `allow` (and the
    /// `allow` removal of an update that ended `lost`).
    Loosening,
}

/// A step boundary of the rule write order.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleStep {
    /// The journal of a half is saved; nothing is persisted yet.
    Journaled(RuleHalf),
    /// The settings write of a half is persisted and verified; its records
    /// are not settled yet.
    Persisted(RuleHalf),
    /// The records of a half are settled (in memory).
    Settled(RuleHalf),
    /// The entry step ran and its records are promoted; the loosening half
    /// has not started.
    EntryStep,
}

/// Test seams of the rule writes, for failure injection. Not part of the
/// stable API.
#[doc(hidden)]
#[derive(Default)]
pub struct RuleHooks<'a> {
    /// Runs before a rule journal is saved; an error fails that save.
    pub journal: Option<&'a dyn Fn(RuleHalf) -> Result<()>>,
    /// Runs at each step boundary; an error stops the run at once, as a
    /// crash would.
    pub step: Option<&'a dyn Fn(RuleStep) -> Result<()>>,
    /// Seams inside the settings write of the tightening half.
    pub tightening: Hooks<'a>,
    /// Seams inside the settings write of the loosening half.
    pub loosening: Hooks<'a>,
}

impl RuleHooks<'_> {
    fn step(&self, step: RuleStep) -> Result<()> {
        self.step.map_or(Ok(()), |hook| hook(step))
    }
}

/// Why the rules of a server are not written.
#[derive(Debug, Clone)]
enum Stop {
    /// The settings file was refused: the entry is blocked.
    Refused(Refusal),
    /// A read or write failed: the entry carries the error.
    Failed(Error),
}

/// The rules of one server.
#[derive(Debug, Clone)]
struct ServerRules {
    /// The settings path of the report.
    settings: PathBuf,
    /// Where the rules are written: `None` for the target's current
    /// settings file, the recorded path for rules recorded elsewhere.
    at: Option<PathBuf>,
    /// The plan, sorted by array and rule.
    rules: Vec<PlannedRule>,
    /// Why the rules (and the entry) are not written.
    stop: Option<Stop>,
    /// Whether the stop came in the loosening half, after the entry step
    /// ran: the entry keeps its own operation and outcome.
    after_entry: bool,
    /// The conflicting manual rules, sorted.
    conflicts: Vec<RuleConflict>,
    /// The number of further manual rules for the server not shown.
    other_rules: usize,
}

impl ServerRules {
    /// The plan for `settings`, before the entry step and without
    /// conflicts.
    fn new(
        settings: PathBuf,
        at: Option<PathBuf>,
        rules: Vec<PlannedRule>,
        stop: Option<Stop>,
    ) -> Self {
        ServerRules {
            settings,
            at,
            rules,
            stop,
            after_entry: false,
            conflicts: Vec::new(),
            other_rules: 0,
        }
    }
}

/// What [`RuleSync::entry`] reports for one entry.
#[derive(Default)]
pub(super) struct EntryRules {
    /// `permission_rule_changes`.
    pub(super) changes: Option<RuleChanges>,
    /// The parts the rules add to the entry notice.
    pub(super) notice: Vec<String>,
    /// Whether the settings file was refused.
    pub(super) refused: bool,
    /// Whether the refusal came in the loosening half, after the entry
    /// step ran: the entry keeps its operation and outcome. Otherwise a
    /// refusal makes the entry `blocked`.
    pub(super) after_entry: bool,
    /// The entry error: `claude-settings-refused`, or a failed settings read
    /// or write.
    pub(super) error: Option<Error>,
}

/// The settings location and its first read.
struct Settings {
    location: std::result::Result<SettingsLocation, Refusal>,
    read: std::result::Result<Presence, PermissionsError>,
}

impl Settings {
    fn file(&self) -> Option<&Path> {
        self.location.as_ref().ok().map(SettingsLocation::file)
    }
}

/// The location of a recorded settings path, for the re-add of a lost owned
/// `deny` / `ask` there: [`SettingsLocation::resolve`] for `env` with
/// `CLAUDE_CONFIG_DIR` set to the recorded path's directory. `None` unless
/// the recorded path is absolute, is named `settings.json` and resolves to
/// itself.
fn recorded_location(
    env: &Environment,
    recorded: &Path,
) -> Option<std::result::Result<SettingsLocation, Refusal>> {
    if !recorded.is_absolute() || recorded.file_name()? != "settings.json" {
        return None;
    }
    let mut env = env.clone();
    env.claude_config_dir = Some(recorded.parent()?.as_os_str().to_owned());
    let location = SettingsLocation::resolve(&env);
    match &location {
        Ok(location) if location.file() != recorded => None,
        _ => Some(location),
    }
}

/// Whether the config root (the directory) of the recorded settings path
/// `settings` exists. A re-add at a recorded path never creates it: a
/// deleted config directory stays deleted.
fn recorded_root_exists(settings: &Path) -> bool {
    settings
        .parent()
        .is_some_and(|root| std::fs::symlink_metadata(root).is_ok())
}

/// The permission-rule run of one Claude Code target.
pub(super) struct RuleSync {
    /// The target environment.
    env: Environment,
    settings: Settings,
    /// The recorded settings paths other than the current one that were read
    /// for a re-add; `None` for a path [`recorded_location`] rejects.
    elsewhere: BTreeMap<PathBuf, Option<Settings>>,
    /// The rules each in-scope server's `tool_policy` renders for Claude
    /// Code, by rule; only servers with such a policy.
    policies: BTreeMap<String, BTreeMap<String, RuleArray>>,
    /// The in-scope servers the target held rule records for at the start.
    recorded: BTreeSet<String>,
    /// The working directory's trusted project rules, for the conflicts.
    project: ProjectRules,
    servers: BTreeMap<String, ServerRules>,
    /// Harness notices: settled journals and released rules.
    pub(super) notices: Vec<String>,
    /// The store flag and target of the commands the notices suggest.
    recovery: Recovery,
    /// Non-fatal conditions of the settings writes, such as a write without
    /// the destination lock, reported as `warning:` lines.
    pub(super) warnings: Vec<String>,
    /// The settings files a lock warning was reported for: both halves
    /// write the same file, and one warning names it once.
    unlocked: BTreeSet<PathBuf>,
    /// Whether a rule journal was saved, so the final state save is due.
    pub(super) wrote: bool,
}

/// The rules a resolved server's policy renders for Claude Code.
fn policies(
    resolution: &Resolution,
    in_scope: &dyn Fn(&str) -> bool,
) -> BTreeMap<String, BTreeMap<String, RuleArray>> {
    resolution
        .servers
        .iter()
        .filter(|server| {
            server.status == Status::Resolved
                && server.harnesses.contains(Harness::Claude)
                && in_scope(&server.name)
        })
        .filter_map(|server| {
            let rules = claude_rules(server.definition.as_ref()?);
            (!rules.is_empty()).then(|| (server.name.clone(), rules))
        })
        .collect()
}

/// The stable text of a settled journal.
fn settled_verb(settled: Settled) -> &'static str {
    match settled {
        Settled::Promoted => "completed",
        Settled::Reverted => "reverted",
        Settled::Dropped => "settled",
    }
}

/// Settles the pending records among `keys` against `presence`; returns
/// what happened to each.
fn settle_keys(
    state: &mut State,
    keys: impl IntoIterator<Item = RuleKey>,
    presence: &Presence,
) -> Vec<(RuleKey, Settled)> {
    let mut settled = Vec::new();
    for key in keys {
        let Some(record) = state.rules.get(&key) else {
            continue;
        };
        if !matches!(record.state, RuleState::Pending { .. }) {
            continue;
        }
        let (record, result) = settle_rule(record, presence.count(key.array, &key.rule));
        match record {
            Some(record) => {
                state.rules.insert(key.clone(), record);
            }
            None => {
                state.rules.remove(&key);
            }
        }
        settled.push((key, result));
    }
    settled
}

/// Settles the pending records of the servers `in_scope` recorded for
/// `settings` against `presence`; returns the notices.
fn settle_at(
    state: &mut State,
    settings: &Path,
    presence: &Presence,
    in_scope: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let keys: Vec<RuleKey> = state
        .rules
        .keys()
        .filter(|key| key.settings == settings && in_scope(key.server()))
        .cloned()
        .collect();
    settle_keys(state, keys, presence)
        .into_iter()
        .map(|(key, settled)| {
            format!(
                "an interrupted write of the permission rule `{}` in `{}` was {}",
                key.rule,
                key.array.key(),
                settled_verb(settled)
            )
        })
        .collect()
}

/// `` `<rule>` (<array>) `` for each key, in key order.
fn rule_list<'a>(keys: impl IntoIterator<Item = &'a RuleKey>) -> String {
    keys.into_iter()
        .map(|key| format!("`{}` ({})", key.rule, key.array.key()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether dalo mcp inserted `array` of `settings`, as its records say.
fn inserted(state: &State, settings: &Path, array: RuleArray) -> bool {
    state.rules.iter().any(|(key, record)| {
        key.settings == settings && key.array == array && record.inserted_array
    })
}

/// Sets `inserted_array` on every record of `(settings, array)`.
fn flag(state: &mut State, settings: &Path, array: RuleArray, value: bool) {
    for (key, record) in &mut state.rules {
        if key.settings == settings && key.array == array {
            record.inserted_array = value;
        }
    }
}

/// An owned record without a write (a take-over); `inserted_array` agrees
/// with the other records of its array.
fn owned_record(state: &State, key: &RuleKey) -> RuleRecord {
    RuleRecord {
        time: state::now(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        state: RuleState::Owned,
        inserted_array: inserted(state, &key.settings, key.array),
    }
}

/// What a write half needs from the executor.
pub(super) struct Exec<'a> {
    pub(super) paths: &'a StorePaths,
    pub(super) lock: &'a StoreLock,
    pub(super) hooks: &'a RuleHooks<'a>,
}

impl RuleSync {
    /// Reads the settings file and settles the pending rule records of the
    /// servers in scope, when any server in scope has a `tool_policy` that
    /// reaches Claude Code or rule records; `None` otherwise (nothing is
    /// read).
    pub(super) fn start(
        env: &Environment,
        resolution: &Resolution,
        state: &mut State,
        in_scope: &dyn Fn(&str) -> bool,
        recovery: &Recovery,
    ) -> Option<Self> {
        let policies = policies(resolution, in_scope);
        let recorded: BTreeSet<String> = state
            .rules
            .keys()
            .map(|key| key.server().to_owned())
            .filter(|server| in_scope(server))
            .collect();
        if policies.is_empty() && recorded.is_empty() {
            return None;
        }
        let location = SettingsLocation::resolve(env);
        let read = match &location {
            Ok(location) => read_presence(location),
            Err(refusal) => Err(PermissionsError::Refused(*refusal)),
        };
        let mut notices = Vec::new();
        if let (Ok(location), Ok(presence)) = (&location, &read) {
            notices.extend(settle_at(state, location.file(), presence, in_scope));
        }
        let project = ProjectRules::read(env);
        notices.extend(project.unreadable().iter().map(|path| {
            format!(
                "the project settings file {} cannot be read; its permission rules are not checked for conflicts",
                path.to_string_lossy()
            )
        }));
        Some(Self {
            env: env.clone(),
            settings: Settings { location, read },
            elsewhere: BTreeMap::new(),
            policies,
            recorded,
            project,
            servers: BTreeMap::new(),
            notices,
            recovery: recovery.clone(),
            warnings: Vec::new(),
            unlocked: BTreeSet::new(),
            wrote: false,
        })
    }

    /// Plans the rules of every planned entry, adds an entry for a server
    /// that has rule records but no planned entry, and releases records of
    /// another settings path under `--relocate` (a dry run only says that
    /// it would).
    pub(super) fn plan(
        &mut self,
        planned: &mut Planned,
        state: &mut State,
        desired: &BTreeMap<String, Desired>,
        take_over: &BTreeSet<String>,
        relocate: bool,
        dry_run: bool,
    ) {
        let current = self.settings.file().map(Path::to_path_buf);
        if relocate && let Some(current) = &current {
            let moved: Vec<RuleKey> = state
                .rules
                .keys()
                .filter(|key| &key.settings != current && self.recorded.contains(key.server()))
                .cloned()
                .collect();
            let mut old: BTreeMap<PathBuf, Vec<&RuleKey>> = BTreeMap::new();
            for key in &moved {
                old.entry(key.settings.clone()).or_default().push(key);
            }
            for (path, keys) in old {
                self.notices.push(if dry_run {
                    format!(
                        "would relocate permission rules from {}: dalo mcp would no longer own {}; any of them still in that file would stay there as a manual rule",
                        path.to_string_lossy(),
                        rule_list(keys)
                    )
                } else {
                    format!(
                        "relocated permission rules from {}: dalo mcp no longer owns {}; any of them still in that file stays there as a manual rule",
                        path.to_string_lossy(),
                        rule_list(keys)
                    )
                });
            }
            for key in &moved {
                state.rules.remove(key);
            }
        }
        if planned.status == PlanStatus::Ready {
            let names: BTreeSet<String> = planned
                .entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect();
            for server in self
                .recorded
                .iter()
                .filter(|server| !names.contains(*server))
            {
                let entry = match desired.get(server) {
                    Some(Desired::Held(reason)) => {
                        let mut entry = PlannedEntry::new(server, Operation::Held);
                        entry.reason = Some(*reason);
                        entry
                    }
                    _ => PlannedEntry::new(server, Operation::Orphaned),
                };
                planned.entries.push(entry);
            }
            planned.entries.sort_by(|a, b| a.name.cmp(&b.name));
        }
        let empty = BTreeMap::new();
        for entry in &planned.entries {
            let name = entry.name.as_str();
            let policy = self.policies.get(name).cloned();
            if policy.is_none() && !self.recorded.contains(name) {
                continue;
            }
            // The resolver's wish, also for an entry the planner did not
            // render (`location_changed`).
            let wanted = if matches!(desired.get(name), Some(Desired::Render { .. })) {
                policy.as_ref().unwrap_or(&empty)
            } else {
                &empty
            };
            let desired = (entry.operation != Operation::Held).then_some(wanted);
            let paths: BTreeSet<PathBuf> = state
                .rules
                .keys()
                .filter(|key| key.server() == name)
                .map(|key| key.settings.clone())
                .collect();
            let elsewhere = paths
                .iter()
                .find(|path| Some(*path) != current.as_ref())
                .cloned();
            let unreadable_now = self.settings.read.as_ref().err().map(stop_of);
            let server = match (unreadable_now, &current, elsewhere) {
                // The current file is refused or unreadable: it is named,
                // also for rules recorded at another path (an unknown
                // location has no file; the recorded path is named then).
                (Some((stop, outcome)), _, _) => ServerRules::new(
                    current
                        .clone()
                        .or_else(|| paths.first().cloned())
                        .unwrap_or_default(),
                    None,
                    unreadable(&owned_rules(state, name), desired, outcome),
                    Some(stop),
                ),
                // Recorded for another settings file: frozen; a lost owned
                // `deny` / `ask` is re-added there.
                (None, _, Some(settings)) => {
                    let mode = match RuleMode::of(entry.operation) {
                        RuleMode::Write => RuleMode::Frozen,
                        mode => mode,
                    };
                    let re_add = paths.len() == 1
                        && !matches!(entry.operation, Operation::Remove | Operation::Orphaned);
                    let input = Recorded {
                        name,
                        desired,
                        mode,
                        take_over: take_over.contains(name),
                    };
                    // A recorded config root that no longer exists is never
                    // created again: the rules stay frozen without a write.
                    let root_gone = !recorded_root_exists(&settings);
                    if root_gone {
                        self.root_gone_notice(&settings);
                    }
                    let read = if re_add && !root_gone {
                        self.read_recorded(&settings, state)
                    } else {
                        None
                    };
                    match read {
                        Some(read) => plan_recorded(state, &settings, read, &input),
                        None => ServerRules::new(
                            settings,
                            None,
                            unreadable(&owned_rules(state, name), desired, RuleOutcome::Frozen),
                            None,
                        ),
                    }
                }
                (None, Some(current), None) => {
                    // Still pending at the current file: its read failed
                    // when settling, so nothing is written.
                    let owned = owned_rules(state, name);
                    let rules = match &self.settings.read {
                        Ok(presence) if !has_pending(state, name) => {
                            let count = |array: RuleArray, rule: &str| presence.count(array, rule);
                            rules::plan_rules(&RuleInput {
                                desired,
                                owned: &owned,
                                count: &count,
                                mode: RuleMode::of(entry.operation),
                                take_over: take_over.contains(name),
                            })
                        }
                        _ => unreadable(&owned, desired, RuleOutcome::Frozen),
                    };
                    ServerRules::new(current.clone(), None, rules, None)
                }
                // A readable file always has a location.
                (None, None, None) => continue,
            };
            let mut server = server;
            let presence = if Some(&server.settings) == current.as_ref() {
                self.settings.read.as_ref().ok()
            } else {
                self.elsewhere
                    .get(&server.settings)
                    .and_then(Option::as_ref)
                    .and_then(|settings| settings.read.as_ref().ok())
            };
            (server.conflicts, server.other_rules) =
                self.conflicts(name, state, &server.settings, presence);
            self.servers.insert(name.to_owned(), server);
        }
    }

    /// The conflicts of `name` and the count of its other manual rules
    /// ([`conflicts_of`]), from `presence` (the user settings file at
    /// `settings`) and the project settings.
    fn conflicts(
        &self,
        name: &str,
        state: &State,
        settings: &Path,
        presence: Option<&Presence>,
    ) -> (Vec<RuleConflict>, usize) {
        let empty = BTreeMap::new();
        let wanted = self.policies.get(name).unwrap_or(&empty);
        conflicts_of(name, wanted, state, settings, presence, &self.project)
    }

    /// The harness notice, once per path, that the config root of the
    /// recorded settings path `settings` no longer exists.
    fn root_gone_notice(&mut self, settings: &Path) {
        let notice = format!(
            "the recorded Claude Code settings location {} no longer exists; its permission rules stay frozen and are not written there; run {} or {} to resolve it",
            settings.parent().unwrap_or(settings).to_string_lossy(),
            self.recovery.hint("sync --provider claude --relocate"),
            self.recovery.hint("unmanage <server> --provider claude"),
        );
        if !self.notices.contains(&notice) {
            self.notices.push(notice);
        }
    }

    /// Reads a recorded settings path other than the current one, once, and
    /// settles the pending records of the servers in scope there; `None`
    /// when [`recorded_location`] rejects the path.
    fn read_recorded(&mut self, path: &Path, state: &mut State) -> Option<&Settings> {
        if !self.elsewhere.contains_key(path) {
            let settings = recorded_location(&self.env, path).map(|location| {
                let read = match &location {
                    Ok(location) => read_presence(location),
                    Err(refusal) => Err(PermissionsError::Refused(*refusal)),
                };
                Settings { location, read }
            });
            if let Some(Settings {
                read: Ok(presence), ..
            }) = &settings
            {
                let recorded = &self.recorded;
                let in_scope = |server: &str| recorded.contains(server);
                self.notices
                    .extend(settle_at(state, path, presence, &in_scope));
            }
            self.elsewhere.insert(path.to_path_buf(), settings);
        }
        self.elsewhere.get(path).and_then(Option::as_ref)
    }

    /// Clears the entry step and the record change of every entry whose
    /// rules are stopped; a refused one becomes `blocked`.
    pub(super) fn hold_back(&self, planned: &mut Planned) {
        for entry in &mut planned.entries {
            let Some(stop) = self
                .servers
                .get(&entry.name)
                .and_then(|server| server.stop.as_ref())
            else {
                continue;
            };
            entry.write = None;
            entry.rendered = None;
            entry.record = RecordChange::Keep;
            if matches!(stop, Stop::Refused(_)) {
                entry.operation = Operation::Blocked;
            }
        }
    }

    /// Stops `server` (once): a refusal blocks every rule not yet applied; a
    /// failure fails the rules of the failed write (`failed`) and skips its
    /// other pending actions. A refusal in the loosening half
    /// (`after_entry`) blocks only the rules not written: the planned ones
    /// and those of the refused write (`failed`, a reverted take-over
    /// included); the rules the run already settled keep their outcome.
    fn stop(
        &mut self,
        server: &str,
        stop: Stop,
        failed: &BTreeSet<(RuleArray, String)>,
        after_entry: bool,
    ) {
        let Some(rules) = self.servers.get_mut(server) else {
            return;
        };
        if rules.stop.is_some() {
            return;
        }
        for rule in &mut rules.rules {
            match &stop {
                Stop::Refused(_) if after_entry => {
                    if rule.outcome == RuleOutcome::Planned
                        || failed.contains(&(rule.array, rule.rule.clone()))
                    {
                        rule.outcome = RuleOutcome::Blocked;
                    }
                }
                Stop::Refused(_) if rule.outcome != RuleOutcome::Applied => {
                    rule.outcome = RuleOutcome::Blocked;
                }
                Stop::Failed(_) if failed.contains(&(rule.array, rule.rule.clone())) => {
                    rule.outcome = RuleOutcome::Failed;
                }
                Stop::Failed(_) if rule.outcome == RuleOutcome::Planned => {
                    rule.outcome = RuleOutcome::Skipped;
                }
                _ => {}
            }
        }
        rules.stop = Some(stop);
        rules.after_entry = after_entry;
    }

    /// Stops the servers a refusal of the settings file at `at` affects:
    /// in the tightening half (before any entry step) every server with
    /// rules in that file, in the loosening half only the half's
    /// `servers`, with the rules of the refused write (`written`) blocked.
    fn refuse(
        &mut self,
        half: RuleHalf,
        at: &Option<PathBuf>,
        servers: &BTreeSet<String>,
        written: &BTreeSet<(String, usize)>,
        refusal: Refusal,
    ) {
        let after_entry = half == RuleHalf::Loosening;
        let stopped: BTreeSet<String> = if after_entry {
            servers.clone()
        } else {
            self.servers_at(at)
        };
        for server in stopped {
            let rules: BTreeSet<(RuleArray, String)> = written
                .iter()
                .filter(|(name, _)| *name == server)
                .filter_map(|(name, index)| {
                    self.servers
                        .get(name)
                        .and_then(|server| server.rules.get(*index))
                })
                .map(|rule| (rule.array, rule.rule.clone()))
                .collect();
            self.stop(&server, Stop::Refused(refusal), &rules, after_entry);
        }
    }

    /// The tightening half, before the entry step. A refusal stops every
    /// server with rules in the refused file: none of their entry steps
    /// runs.
    pub(super) fn tighten(&mut self, exec: &Exec<'_>, state: &mut State) -> Result<()> {
        let members: Vec<(String, usize)> = self
            .servers
            .iter()
            .filter(|(_, server)| server.stop.is_none())
            .flat_map(|(name, server)| {
                server
                    .rules
                    .iter()
                    .enumerate()
                    .filter(|(_, rule)| rule.tightening())
                    .map(|(index, _)| (name.clone(), index))
                    .collect::<Vec<_>>()
            })
            .collect();
        self.write_half(RuleHalf::Tightening, &members, exec, state)
    }

    /// The loosening half, after the entry step: for each server whose
    /// entry step verified or needed no CLI call, its loosening changes; for
    /// an update that ended `lost`, the removal of its owned `allow`; every
    /// other server's loosening changes are skipped.
    pub(super) fn loosen(
        &mut self,
        exec: &Exec<'_>,
        state: &mut State,
        planned: &Planned,
        results: &BTreeMap<String, EntryResult>,
    ) -> Result<()> {
        exec.hooks.step(RuleStep::EntryStep)?;
        let mut members = Vec::new();
        for entry in &planned.entries {
            let Some(server) = self.servers.get_mut(&entry.name) else {
                continue;
            };
            if server.stop.is_some() {
                continue;
            }
            let result = results.get(&entry.name).map(|result| &result.outcome);
            let verified = match (entry.write, result) {
                (None, _) => true,
                (Some(_), Some(EntryOutcome::Applied)) => true,
                (Some(_), Some(EntryOutcome::Lost { .. })) => {
                    rules::lose_entry(&mut server.rules);
                    false
                }
                _ => false,
            };
            for (index, rule) in server.rules.iter_mut().enumerate() {
                if rule.outcome != RuleOutcome::Planned {
                    continue;
                }
                let lost_allow = rule.array == RuleArray::Allow
                    && rule.action == RuleAction::Remove
                    && !verified;
                if (verified && rule.loosening()) || lost_allow {
                    members.push((entry.name.clone(), index));
                } else if rule.loosening() {
                    rule.outcome = RuleOutcome::Skipped;
                }
            }
        }
        self.write_half(RuleHalf::Loosening, &members, exec, state)
    }

    /// Journals, persists and settles one half: the rules `members` names
    /// (server, index into its plan), one write per settings file (the
    /// current one first, then each recorded one).
    fn write_half(
        &mut self,
        half: RuleHalf,
        members: &[(String, usize)],
        exec: &Exec<'_>,
        state: &mut State,
    ) -> Result<()> {
        let mut groups: BTreeMap<Option<PathBuf>, Vec<(String, usize)>> = BTreeMap::new();
        for (name, index) in members {
            if let Some(server) = self.servers.get(name) {
                groups
                    .entry(server.at.clone())
                    .or_default()
                    .push((name.clone(), *index));
            }
        }
        for (at, members) in groups {
            let location = match &at {
                None => self.settings.location.clone().ok(),
                Some(path) => self
                    .elsewhere
                    .get(path)
                    .and_then(Option::as_ref)
                    .and_then(|settings| settings.location.clone().ok()),
            };
            // A recorded config root removed since planning stays removed:
            // its rules are frozen without a write.
            if let Some(path) = &at
                && !recorded_root_exists(path)
            {
                self.root_gone_notice(path);
                for member in &members {
                    if let Some(rule) = self.rule_mut(member) {
                        rule.outcome = RuleOutcome::Frozen;
                    }
                }
                continue;
            }
            // A missing location stopped its servers when planning.
            if let Some(location) = location {
                self.write_at(half, &location, &at, &members, exec, state)?;
            }
        }
        Ok(())
    }

    /// Reports the warnings of one settings write, a lock warning only once
    /// per settings file.
    fn warn(&mut self, warnings: &[StoreWarning]) {
        for warning in warnings {
            if let StoreWarning::DestinationUnlocked(lock) = warning
                && !self.unlocked.insert(lock.destination().to_path_buf())
            {
                continue;
            }
            self.warnings.push(warning.to_string());
        }
    }

    /// The servers whose rules are written at `at`.
    fn servers_at(&self, at: &Option<PathBuf>) -> BTreeSet<String> {
        self.servers
            .iter()
            .filter(|(_, server)| &server.at == at)
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// One half at one settings file (see [`RuleSync::write_half`]).
    fn write_at(
        &mut self,
        half: RuleHalf,
        location: &SettingsLocation,
        at: &Option<PathBuf>,
        members: &[(String, usize)],
        exec: &Exec<'_>,
        state: &mut State,
    ) -> Result<()> {
        if members.is_empty() {
            return Ok(());
        }
        let settings = location.file().to_path_buf();
        let servers: BTreeSet<String> = members.iter().map(|(name, _)| name.clone()).collect();
        let fresh = match read_presence(location) {
            Ok(presence) => presence,
            Err(error) => {
                self.fail(half, at, &servers, members, error);
                return Ok(());
            }
        };
        let key = |rule: &PlannedRule| RuleKey {
            settings: settings.clone(),
            array: rule.array,
            rule: rule.rule.clone(),
        };
        // Reconcile with the fresh read: an addition that is present now and
        // a removal that is gone now need no write.
        let mut edits: Vec<(RuleKey, RuleOp, (String, usize))> = Vec::new();
        // The take-overs, recorded below after the snapshot, so a refusal
        // of this write reverts them with the journal.
        let mut taken: Vec<(RuleKey, (String, usize))> = Vec::new();
        for (name, index) in members {
            let Some(rule) = self
                .servers
                .get_mut(name)
                .and_then(|server| server.rules.get_mut(*index))
            else {
                continue;
            };
            let key = key(rule);
            let count = fresh.count(rule.array, &rule.rule);
            match rule.action {
                RuleAction::TakeOver if count > 0 => taken.push((key, (name.clone(), *index))),
                RuleAction::TakeOver | RuleAction::None => rule.outcome = RuleOutcome::Skipped,
                // A lost rule that is back: still owned.
                RuleAction::Add if count > 0 && rule.change != RuleChangeKind::Add => {
                    rule.outcome = RuleOutcome::Applied;
                }
                // An identical manual rule appeared: a rule-level collision.
                RuleAction::Add if count > 0 => {
                    rule.action = RuleAction::None;
                    rule.outcome = RuleOutcome::Collision;
                }
                RuleAction::Remove if count == 0 => {
                    state.rules.remove(&key);
                    rule.outcome = RuleOutcome::Applied;
                }
                RuleAction::Add => edits.push((key, RuleOp::Add, (name.clone(), *index))),
                RuleAction::Remove => edits.push((key, RuleOp::Remove, (name.clone(), *index))),
            }
        }
        let snapshot = state.rules.clone();
        for (key, member) in &taken {
            let record = owned_record(state, key);
            state.rules.insert(key.clone(), record);
            if let Some(rule) = self.rule_mut(member) {
                rule.outcome = RuleOutcome::Recorded;
            }
        }
        if edits.is_empty() {
            return Ok(());
        }
        let failed: BTreeSet<(String, usize)> =
            edits.iter().map(|(_, _, member)| member.clone()).collect();
        // The rules a failed journal fails: the edits and the take-overs,
        // which are reverted with it.
        let reverted: BTreeSet<(String, usize)> = failed
            .iter()
            .chain(taken.iter().map(|(_, member)| member))
            .cloned()
            .collect();
        if let Some(hook) = exec.hooks.journal
            && let Err(error) = hook(half)
        {
            state.rules = snapshot;
            self.fail_members(&reverted, Stop::Failed(error));
            return Ok(());
        }
        // Decide `inserted_array` before the write: an addition to a
        // missing array inserts it.
        let earlier: BTreeSet<RuleArray> = RuleArray::ALL
            .into_iter()
            .filter(|array| inserted(state, &settings, *array))
            .collect();
        let inserting: BTreeSet<RuleArray> = edits
            .iter()
            .filter(|(key, op, _)| *op == RuleOp::Add && !fresh.has_array(key.array))
            .map(|(key, _, _)| key.array)
            .collect();
        for array in &inserting {
            flag(state, &settings, *array, true);
        }
        for (key, op, _) in &edits {
            let prior_count = u64::try_from(fresh.count(key.array, &key.rule)).unwrap_or(u64::MAX);
            let record = RuleRecord {
                time: state::now(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                state: RuleState::Pending {
                    op: *op,
                    prior_count,
                },
                inserted_array: earlier.contains(&key.array) || inserting.contains(&key.array),
            };
            state.rules.insert(key.clone(), record);
        }
        if let Err(error) = state::save(exec.paths, exec.lock, state) {
            // The take-overs are reverted with the journal.
            state.rules = snapshot;
            self.fail_members(&reverted, Stop::Failed(error));
            return Ok(());
        }
        self.wrote = true;
        exec.hooks.step(RuleStep::Journaled(half))?;
        let mut set = EditSet::new();
        for (key, op, _) in &edits {
            match op {
                RuleOp::Add => set.add(key.array, key.rule.clone()),
                RuleOp::Remove => set.remove(key.array, key.rule.clone()),
            };
        }
        for array in &earlier {
            set.inserted_earlier(*array);
        }
        let hooks = match half {
            RuleHalf::Tightening => &exec.hooks.tightening,
            RuleHalf::Loosening => &exec.hooks.loosening,
        };
        let keys: Vec<RuleKey> = edits.iter().map(|(key, _, _)| key.clone()).collect();
        match apply_rules(location, &set, hooks) {
            Ok(outcome) => {
                self.warn(&outcome.warnings);
                exec.hooks.step(RuleStep::Persisted(half))?;
                // The flag follows what the write actually did.
                for array in edits.iter().map(|(key, _, _)| key.array) {
                    let actual = outcome.inserted_arrays.contains(&array);
                    if actual != inserting.contains(&array) && !earlier.contains(&array) {
                        flag(state, &settings, array, actual);
                    }
                }
                if let Ok(presence) = read_presence(location) {
                    settle_keys(state, keys, &presence);
                }
                for member in &failed {
                    if let Some(rule) = self.rule_mut(member) {
                        rule.outcome = RuleOutcome::Applied;
                    }
                }
                exec.hooks.step(RuleStep::Settled(half))?;
            }
            Err(PermissionsError::Refused(refusal)) => {
                // Nothing was written, and no take-over is recorded.
                state.rules = snapshot;
                self.refuse(half, at, &servers, &reverted, refusal);
            }
            Err(error) => {
                // A failed write may have persisted (a failed restore, or a
                // failure after the persist): settle against the file.
                if let Ok(presence) = read_presence(location) {
                    settle_keys(state, keys, &presence);
                }
                let error = match error {
                    PermissionsError::NotVerified { restored } => Error::HarnessVerifyFailed {
                        path: settings.clone(),
                        restored: Some(restored),
                    },
                    PermissionsError::Failed(error) => error,
                    // Matched by the arm above; kept total for the type.
                    PermissionsError::Refused(refusal) => Error::ClaudeSettingsRefused {
                        path: settings.clone(),
                        refusal: refusal.code(),
                    },
                };
                self.fail_members(&failed, Stop::Failed(error));
            }
        }
        Ok(())
    }

    fn rule_mut(&mut self, (name, index): &(String, usize)) -> Option<&mut PlannedRule> {
        self.servers
            .get_mut(name)
            .and_then(|server| server.rules.get_mut(*index))
    }

    /// Stops the servers of `members` with `stop`, failing those rules.
    fn fail_members(&mut self, members: &BTreeSet<(String, usize)>, stop: Stop) {
        let mut by_server: BTreeMap<String, BTreeSet<(RuleArray, String)>> = BTreeMap::new();
        for (name, index) in members {
            if let Some(rule) = self
                .servers
                .get(name)
                .and_then(|server| server.rules.get(*index))
            {
                by_server
                    .entry(name.clone())
                    .or_default()
                    .insert((rule.array, rule.rule.clone()));
            }
        }
        for (server, failed) in by_server {
            self.stop(&server, stop.clone(), &failed, false);
        }
    }

    /// A failed fresh read before a half: a refusal stops every server of
    /// the file (the tightening half) or the half's servers; any other error
    /// fails them.
    fn fail(
        &mut self,
        half: RuleHalf,
        at: &Option<PathBuf>,
        servers: &BTreeSet<String>,
        members: &[(String, usize)],
        error: PermissionsError,
    ) {
        match error {
            PermissionsError::Refused(refusal) => {
                self.refuse(half, at, servers, &BTreeSet::new(), refusal);
            }
            PermissionsError::Failed(error) => {
                let members = members.iter().cloned().collect();
                self.fail_members(&members, Stop::Failed(error));
            }
            PermissionsError::NotVerified { .. } => {}
        }
    }

    /// The report of one entry.
    pub(super) fn entry(&self, name: &str) -> EntryRules {
        let Some(server) = self.servers.get(name) else {
            return EntryRules::default();
        };
        let refused = match &server.stop {
            Some(Stop::Refused(refusal)) => Some(*refusal),
            _ => None,
        };
        let error = match &server.stop {
            Some(Stop::Refused(refusal)) => Some(Error::ClaudeSettingsRefused {
                path: server.settings.clone(),
                refusal: refusal.code(),
            }),
            Some(Stop::Failed(error)) => Some(error.clone()),
            None => None,
        };
        EntryRules {
            changes: Some(RuleChanges {
                settings: server.settings.clone(),
                rules: server.rules.iter().map(PlannedRule::report).collect(),
                conflicts: server.conflicts.clone(),
                other_rules: server.other_rules,
                refused: refused.map(Refusal::code),
            }),
            notice: rules::notice_parts(name, &server.rules, &self.recovery),
            refused: refused.is_some(),
            after_entry: refused.is_some() && server.after_entry,
            error,
        }
    }

    /// The harness notices: the settled journals and released rules, the
    /// restart notice after a tightening change and the limitation notice
    /// after any change, each once.
    pub(super) fn harness_notices(&self) -> Vec<String> {
        let mut notices = self.notices.clone();
        let changes: Vec<RuleChanges> = self
            .servers
            .keys()
            .filter_map(|name| self.entry(name).changes)
            .collect();
        if changes.iter().any(RuleChanges::tightens) {
            notices.push(RESTART_NOTICE.to_owned());
        }
        if changes
            .iter()
            .flat_map(|changes| &changes.rules)
            .any(|change| matches!(change.outcome, RuleOutcome::Applied | RuleOutcome::Planned))
        {
            notices.push(LIMITATION_NOTICE.to_owned());
        }
        notices
    }
}

/// The stop and the rule outcome of a failed read of the settings file.
fn stop_of(error: &PermissionsError) -> (Stop, RuleOutcome) {
    match error {
        PermissionsError::Refused(refusal) => (Stop::Refused(*refusal), RuleOutcome::Blocked),
        PermissionsError::Failed(error) => (Stop::Failed(error.clone()), RuleOutcome::Failed),
        // Only a write verifies; kept total for the type.
        PermissionsError::NotVerified { .. } => {
            (Stop::Refused(Refusal::Stale), RuleOutcome::Blocked)
        }
    }
}

/// The rules recorded for `server`, at any settings path and in any status.
fn owned_rules(state: &State, server: &str) -> BTreeSet<(RuleArray, String)> {
    state
        .rules
        .keys()
        .filter(|key| key.server() == server)
        .map(|key| (key.array, key.rule.clone()))
        .collect()
}

/// Whether a rule record of `server` is still pending (not settled as
/// owned).
fn has_pending(state: &State, server: &str) -> bool {
    state
        .rules
        .iter()
        .any(|(key, record)| key.server() == server && !matches!(record.state, RuleState::Owned))
}

/// What [`plan_recorded`] needs of one server.
struct Recorded<'a> {
    name: &'a str,
    desired: Option<&'a BTreeMap<String, RuleArray>>,
    /// `frozen`, or `waiting` for an entry that waits.
    mode: RuleMode,
    take_over: bool,
}

/// The rules of a server recorded for the settings path `settings` other
/// than the current one, read as `read`: frozen (or waiting), so only a lost
/// owned `deny` / `ask` is re-added there. A record still pending after
/// settling (the read failed) keeps every rule frozen; a refused or failed
/// read stops the server, as at the current path.
fn plan_recorded(
    state: &State,
    settings: &Path,
    read: &Settings,
    input: &Recorded<'_>,
) -> ServerRules {
    let owned = owned_rules(state, input.name);
    let (rules, stop) = match &read.read {
        Err(error) => {
            let (stop, outcome) = stop_of(error);
            (unreadable(&owned, input.desired, outcome), Some(stop))
        }
        Ok(_) if has_pending(state, input.name) => {
            (unreadable(&owned, input.desired, RuleOutcome::Frozen), None)
        }
        Ok(presence) => {
            let count = |array: RuleArray, rule: &str| presence.count(array, rule);
            let rules = rules::plan_rules(&RuleInput {
                desired: input.desired,
                owned: &owned,
                count: &count,
                mode: input.mode,
                take_over: input.take_over,
            });
            (rules, None)
        }
    };
    ServerRules::new(
        settings.to_path_buf(),
        Some(settings.to_path_buf()),
        rules,
        stop,
    )
}

/// The rules of a server whose settings file cannot be read: every owned
/// rule `keep` and every policy rule it does not own `add`, all with
/// `outcome`.
fn unreadable(
    owned: &BTreeSet<(RuleArray, String)>,
    desired: Option<&BTreeMap<String, RuleArray>>,
    outcome: RuleOutcome,
) -> Vec<PlannedRule> {
    let wanted: BTreeSet<(RuleArray, String)> = desired
        .into_iter()
        .flatten()
        .map(|(rule, array)| (*array, rule.clone()))
        .collect();
    owned
        .union(&wanted)
        .map(|(array, rule)| PlannedRule {
            array: *array,
            rule: rule.clone(),
            change: if owned.contains(&(*array, rule.clone())) {
                RuleChangeKind::Keep
            } else {
                RuleChangeKind::Add
            },
            action: RuleAction::None,
            outcome,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Environment {
        Environment {
            home: Some("/home/me".into()),
            claude_config_dir: Some("/somewhere/else".into()),
            ..Environment::default()
        }
    }

    fn planned_rule(array: RuleArray, rule: &str) -> PlannedRule {
        PlannedRule {
            array,
            rule: rule.to_owned(),
            change: RuleChangeKind::Add,
            action: RuleAction::Add,
            outcome: RuleOutcome::Planned,
        }
    }

    #[test]
    fn both_halves_without_the_lock_should_report_one_warning_for_the_settings_file() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        std::fs::create_dir(&claude).unwrap();
        let settings = claude.join("settings.json");
        std::fs::write(&settings, "{}\n").unwrap();
        let env = Environment {
            home: Some(root.path().join("home").into_os_string()),
            claude_config_dir: Some(claude.into_os_string()),
            ..Environment::default()
        };
        let paths = StorePaths::new(root.path().join("store"));
        crate::mcp::store::init(&paths, false).unwrap();
        let lock = paths.acquire_lock().unwrap();
        let mut state = state::load(&paths).unwrap();
        let location = SettingsLocation::resolve(&env).unwrap();
        let read = read_presence(&location);
        // One server with a tightening `deny` and a loosening `allow`.
        let server = ServerRules::new(
            settings.clone(),
            None,
            vec![
                planned_rule(RuleArray::Allow, "mcp__x__read"),
                planned_rule(RuleArray::Deny, "mcp__x__delete"),
            ],
            None,
        );
        let mut rules = RuleSync {
            env,
            settings: Settings {
                location: Ok(location),
                read,
            },
            elsewhere: BTreeMap::new(),
            policies: BTreeMap::new(),
            recorded: BTreeSet::new(),
            project: ProjectRules::default(),
            servers: BTreeMap::from([("x".to_owned(), server)]),
            notices: Vec::new(),
            recovery: Recovery::default(),
            warnings: Vec::new(),
            unlocked: BTreeSet::new(),
            wrote: false,
        };
        let hooks = RuleHooks::default();
        let exec = Exec {
            paths: &paths,
            lock: &lock,
            hooks: &hooks,
        };
        let planned = Planned {
            status: PlanStatus::Ready,
            entries: vec![PlannedEntry::new("x", Operation::Unchanged)],
            relocated_from: BTreeSet::new(),
        };

        let _forced = crate::destination_lock::force_lock_error(rustix::io::Errno::OPNOTSUPP);
        rules.tighten(&exec, &mut state).unwrap();
        let tightened = std::fs::read_to_string(&settings).unwrap();
        assert!(tightened.contains("mcp__x__delete"), "{tightened}");
        assert!(!tightened.contains("mcp__x__read"), "{tightened}");
        rules
            .loosen(&exec, &mut state, &planned, &BTreeMap::new())
            .unwrap();
        let loosened = std::fs::read_to_string(&settings).unwrap();
        assert!(loosened.contains("mcp__x__read"), "{loosened}");

        // Two unlocked writes of one file: one warning names it.
        assert_eq!(rules.warnings.len(), 1, "{:?}", rules.warnings);
        assert!(
            rules.warnings[0].contains(&settings.display().to_string()),
            "{:?}",
            rules.warnings
        );
        assert!(
            rules.warnings[0].contains("does not support"),
            "{:?}",
            rules.warnings
        );
        let outcomes: Vec<RuleOutcome> = rules.servers["x"]
            .rules
            .iter()
            .map(|rule| rule.outcome)
            .collect();
        assert_eq!(outcomes, [RuleOutcome::Applied, RuleOutcome::Applied]);
    }

    #[test]
    fn a_recorded_location_should_resolve_only_an_absolute_settings_json() {
        let recorded = Path::new("/old/claude/settings.json");
        let location = recorded_location(&env(), recorded).unwrap().unwrap();
        assert_eq!(location.file(), recorded);
        for rejected in [
            "claude/settings.json",
            "/old/claude/settings.local.json",
            "/old/claude/other.json",
            "/",
        ] {
            assert!(
                recorded_location(&env(), Path::new(rejected)).is_none(),
                "{rejected}"
            );
        }
    }
}
