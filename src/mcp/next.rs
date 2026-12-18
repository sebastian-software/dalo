//! `dalo mcp next`: one recommendation for what to do next, from the state
//! `status` sees. Reads store and provider files without writing them or
//! running a provider CLI. Inherited sources are inspected through Git.
//!
//! The store view and the source snapshots are loaded once; the status
//! facts ([`crate::mcp::status::build_from`]), the resolution and the names each
//! source offers come from that one load and are reduced to a [`Summary`].
//! Only when rule 13 is reached is the inventory read separately
//! ([`crate::mcp::inventory::build`]), which loads the store and resolves the
//! selections again.
//! The pure [`decide`] reports the first matching rule (one action, one
//! reason, at most one command), in this order: unblock writes first, then
//! what the user asked for, then onboarding:
//!
//! 1. the store is not initialized: `init`;
//! 2. a record is pending (an interrupted write): `sync`;
//! 3. a harness location failed, changed or is unsupported, or an entry
//!    drifted: `doctor`;
//! 4. an entry would be a collision, an identical collision, blocked or
//!    unsupported: `inspect_sync`;
//! 5. a selection is held as `invalid_winner` or `source_unavailable`: `resolve`;
//! 6. a selection is not offered and looks like a typo of an offered name
//!    ([`crate::mcp::suggest::likely_typo`]: an edit within the limit, not a
//!    name that only extends or shortens it): `check_name`;
//! 7. a selected server waits for approval: `approve`;
//! 8. a selected server's audit findings are not accepted: `accept_risk`
//!    (no command; the reason holds a template, the reason is the user's);
//! 9. the next sync would add, update, remove, re-add a vanished entry,
//!    drop an orphaned record, or re-add a missing owned `deny` or `ask`
//!    permission rule of a Claude Code entry: `sync`;
//! 10. a selected server misses variables in this shell: `set_variables`
//!     (no command; names only, never values);
//! 11. a selection is not offered and is no likely typo (a deliberate
//!     early selection, such as `linear2` next to `linear`): `not_offered`;
//! 12. nothing is selected, but a source offers servers: `select`;
//! 13. nothing is selected or offered, and the inventory has an unmanaged
//!     user-scope entry whose name passes the name rule: `adopt`;
//! 14. nothing is selected, offered or adoptable: `add_source` (no command);
//! 15. something is selected, and every harness the selected servers target
//!     is not present: `doctor`;
//! 16. otherwise `none`.
//!
//! Several matching servers in one rule: the first by name. The inventory is
//! read only when rule 13 is reached, and the rule is skipped when it cannot
//! be built (for example without a current directory). A printed command
//! holds only values that pass the name rule, plus the user's own `--store`
//! path, shell-quoted, when the call used `--store`. When that path is not
//! valid UTF-8, no command, template or command pointer is printed; the
//! reason still names the action.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::json;

use crate::error::shell_quote_argument;
use crate::mcp::adapter::{DiscoveredScope, registry};
use crate::mcp::config::Harness;
use crate::mcp::definition::is_valid_name;
use crate::mcp::error::{Error, Result};
use crate::mcp::inventory::{self, Class, InventoryOptions, StoreView};
use crate::mcp::output::Report;
use crate::mcp::resolver::{HoldReason, Resolution, Status as Resolved};
use crate::mcp::source::{
    load_snapshots, offered_names, remember_recorded_choices, resolve_snapshots,
};
use crate::mcp::status::{
    LocationState, PermissionRules, RecordedState, Status, StatusOptions, build_from,
};
use crate::mcp::store::{Environment, StorePaths};
use crate::mcp::suggest::{did_you_mean, likely_typo, suggest};
use crate::mcp::sync::Operation;

/// What `next` recommends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Rule 1: create the store.
    Init,
    /// Rules 2 and 9: preview and run a sync.
    Sync,
    /// Rules 3 and 15: let `doctor` show a harness file or drift problem,
    /// or that no targeted harness is present.
    Doctor,
    /// Rule 4: preview the sync that would report a collision or block.
    InspectSync,
    /// Rule 5: `resolve` names the invalid winner or unavailable source.
    Resolve,
    /// Rule 6: a selected name looks like a typo of an offered one.
    CheckName,
    /// Rule 7: preview an approval.
    Approve,
    /// Rule 8: the user accepts the audit findings with their own reason.
    AcceptRisk,
    /// Rule 10: set the variables a selected server reads.
    SetVariables,
    /// Rule 11: no source offers a selected name yet.
    NotOffered,
    /// Rule 12: select servers a source offers.
    Select,
    /// Rule 13: adopt an existing user-scope entry.
    Adopt,
    /// Rule 14: add a source.
    AddSource,
    /// Rule 16: nothing to do.
    None,
}

impl Action {
    /// The stable snake_case code. It is a value, not a command:
    /// `accept_risk` names the `dalo mcp accept-risk` subcommand.
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Init => "init",
            Action::Sync => "sync",
            Action::Doctor => "doctor",
            Action::InspectSync => "inspect_sync",
            Action::Resolve => "resolve",
            Action::CheckName => "check_name",
            Action::Approve => "approve",
            Action::AcceptRisk => "accept_risk",
            Action::SetVariables => "set_variables",
            Action::NotOffered => "not_offered",
            Action::Select => "select",
            Action::Adopt => "adopt",
            Action::AddSource => "add_source",
            Action::None => "none",
        }
    }
}

/// A server in one harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    /// The server.
    pub server: String,
    /// The harness.
    pub harness: Harness,
}

/// A server in one harness with the operation the next sync would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operated {
    /// The server.
    pub server: String,
    /// The harness.
    pub harness: Harness,
    /// The operation.
    pub operation: Operation,
}

/// A harness location that is not readable as planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationIssue {
    /// The harness.
    pub harness: Harness,
    /// The harness file, when it was resolved.
    pub file: Option<String>,
    /// `failed`, `location_changed` or `unsupported`.
    pub state: LocationState,
    /// The error code of a failed location.
    pub code: Option<&'static str>,
}

/// A held selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The server.
    pub server: String,
    /// Why it is held.
    pub reason: HoldReason,
    /// The source that causes the hold.
    pub source: Option<String>,
}

/// A selection no source offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unoffered {
    /// The server.
    pub server: String,
    /// Similar offered names.
    pub suggestions: Vec<String>,
    /// Whether the server looks like a typo of an offered name (rule 6),
    /// not a deliberate early selection (rule 11).
    pub typo: bool,
}

/// A selected server whose shell lacks variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// The server.
    pub server: String,
    /// The variable names, sorted.
    pub variables: Vec<String>,
}

/// The facts the rules read, reduced from `status`, the resolution and the
/// source snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Whether the store is initialized.
    pub initialized: bool,
    /// Entries with a pending record.
    pub pending: Vec<Located>,
    /// Harness locations that failed, changed or are unsupported.
    pub locations: Vec<LocationIssue>,
    /// Entries that drifted.
    pub drift: Vec<Located>,
    /// Entries the next sync would report as a collision, an identical
    /// collision, blocked or unsupported.
    pub inspect: Vec<Operated>,
    /// Selections held as `invalid_winner` or `source_unavailable`.
    pub held: Vec<Held>,
    /// Selections no source offers.
    pub not_offered: Vec<Unoffered>,
    /// Selections waiting for approval (the source holds them).
    pub pending_approval: Vec<Held>,
    /// Selections whose audit findings are not accepted.
    pub risk_not_accepted: Vec<Held>,
    /// Entries the next sync would add, update, remove, re-add or drop.
    pub sync: Vec<Operated>,
    /// Claude Code entries whose owned `deny` or `ask` permission rules are
    /// missing from the settings file; the next sync re-adds them.
    pub permission_rules: Vec<Located>,
    /// Selected servers missing variables in this shell.
    pub missing: Vec<Missing>,
    /// Whether anything is selected.
    pub selected: bool,
    /// The sources that offer at least one server, sorted.
    pub offering: Vec<String>,
    /// The harnesses the selected servers target, sorted, when
    /// every one of them is not present; empty otherwise.
    pub absent: Vec<Harness>,
}

/// What rule 13 and 14 need from the inventory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryFacts {
    /// Unmanaged user-scope entries whose names pass the name rule.
    pub adoptable: Vec<Located>,
    /// Whether a project scope holds entries.
    pub project_entries: bool,
}

/// The recommendation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advice {
    /// The action.
    pub action: Action,
    /// The command to run, when one fits.
    pub command: Option<String>,
    /// Why, in one sentence.
    pub reason: String,
    /// The server the advice is about.
    pub server: Option<String>,
}

impl Advice {
    fn new(action: Action, command: Option<String>, reason: String) -> Self {
        Self {
            action,
            command,
            reason,
            server: None,
        }
    }

    fn about(mut self, server: &str) -> Self {
        self.server = Some(server.to_owned());
        self
    }
}

/// A subcommand and its arguments, with target support defined here so a
/// value such as the store path cannot change the scope of a recommendation.
pub(super) enum SuggestedCommand<'a> {
    Init,
    Sync,
    Doctor,
    Resolve,
    Unselect(&'a str),
    Approve {
        server: &'a str,
        source: Option<&'a str>,
    },
    AcceptRisk(&'a str),
    SourceList,
    SelectAll(&'a str),
    Adopt {
        harness: Harness,
        server: &'a str,
    },
    Inventory,
    /// `dalo mcp next`, which reads what the compact summary cannot; with
    /// a target, `next` of that named target.
    Next,
    /// `dalo mcp next --all-targets`, for what spans several targets.
    NextAllTargets,
}

fn name(value: &str) -> Option<&str> {
    is_valid_name(value).then_some(value)
}

impl SuggestedCommand<'_> {
    pub(super) fn render(self, invocation: Option<&str>, target: Option<&str>) -> Option<String> {
        let invocation = invocation?;
        let (words, target) = match self {
            Self::Init => ("init --dry-run".to_owned(), None),
            Self::Sync => ("sync --dry-run".to_owned(), target),
            Self::Doctor => ("doctor".to_owned(), target),
            Self::Resolve => ("resolve".to_owned(), target),
            Self::Unselect(server) => (format!("unselect {} --dry-run", name(server)?), target),
            Self::Approve { server, source } => {
                let mut words = format!("approve {}", name(server)?);
                if let Some(source) = source {
                    words.push_str(&format!(" --source {}", name(source)?));
                }
                words.push_str(" --dry-run");
                (words, None)
            }
            Self::AcceptRisk(server) => (
                format!("accept-risk {} --reason \"<why>\" --dry-run", name(server)?),
                None,
            ),
            Self::SourceList => ("source list".to_owned(), None),
            Self::SelectAll(source) => (
                format!("select --all-from {} --dry-run", name(source)?),
                target,
            ),
            Self::Adopt { harness, server } => (
                format!("adopt {}:user:{}", harness.as_str(), name(server)?),
                target,
            ),
            Self::Inventory => ("inventory".to_owned(), target),
            Self::Next => ("next".to_owned(), target),
            Self::NextAllTargets => ("next --all-targets".to_owned(), None),
        };
        let target = match target {
            Some(target) => Some(name(target)?),
            None => None,
        };
        Some(compose(invocation, &words, target))
    }
}

fn first_by<T>(items: &[T], key: impl Fn(&T) -> (&str, usize)) -> Option<&T> {
    items.iter().min_by(|a, b| key(a).cmp(&key(b)))
}

/// The registry position of a harness, for a stable order within a name.
fn harness_order(harness: Harness) -> usize {
    registry()
        .iter()
        .position(|adapter| adapter.harness() == harness)
        .unwrap_or(usize::MAX)
}

fn located_key(item: &Located) -> (&str, usize) {
    (item.server.as_str(), harness_order(item.harness))
}

fn operated_key(item: &Operated) -> (&str, usize) {
    (item.server.as_str(), harness_order(item.harness))
}

fn held_key(item: &Held) -> (&str, usize) {
    (item.server.as_str(), 0)
}

fn unoffered_key(item: &Unoffered) -> (&str, usize) {
    (item.server.as_str(), 0)
}

/// Evaluates the rules in order and returns the first match. `invocation`
/// is `dalo mcp`, with the user's `--store` when the call used it, or `None`
/// when that path cannot be printed (then no command, template or command
/// pointer is given); `inventory` is called only when rule 13 is reached
/// and returns `None` when the inventory cannot be built.
fn decide(
    summary: &Summary,
    invocation: Option<&str>,
    target: Option<&str>,
    inventory: impl FnOnce() -> Option<InventoryFacts>,
) -> Advice {
    let render = |command: SuggestedCommand<'_>| command.render(invocation, target);
    let sync = render(SuggestedCommand::Sync);
    // 1.
    if !summary.initialized {
        return Advice::new(
            Action::Init,
            render(SuggestedCommand::Init),
            "the store is not initialized; preview creating it".to_owned(),
        );
    }
    // 2.
    if let Some(item) = first_by(&summary.pending, located_key) {
        return Advice::new(
            Action::Sync,
            sync,
            format!(
                "a write of `{}` to {} was interrupted; the next sync settles it",
                item.server,
                item.harness.as_str()
            ),
        )
        .about(&item.server);
    }
    // 3.
    if let Some(issue) = summary.locations.first() {
        let file = issue.file.as_deref().unwrap_or("(unresolved)");
        let harness = issue.harness.as_str();
        let what = match issue.state {
            LocationState::LocationChanged => format!(
                "dalo-mcp's records for {harness} belong to another file than {file} (location changed)"
            ),
            LocationState::Unsupported => {
                format!(
                    "the {harness} configuration {file} has an entry root dalo mcp does not edit"
                )
            }
            _ => format!(
                "the {harness} configuration {file} could not be read{}",
                issue
                    .code
                    .map_or_else(String::new, |code| format!(" ({code})"))
            ),
        };
        return Advice::new(
            Action::Doctor,
            render(SuggestedCommand::Doctor),
            format!("{what}; doctor shows the details"),
        );
    }
    if let Some(item) = first_by(&summary.drift, located_key) {
        return Advice::new(
            Action::Doctor,
            render(SuggestedCommand::Doctor),
            format!(
                "`{}` was changed in {} outside dalo mcp (drift); doctor shows the details",
                item.server,
                item.harness.as_str()
            ),
        )
        .about(&item.server);
    }
    // 4.
    if let Some(item) = first_by(&summary.inspect, operated_key) {
        return Advice::new(
            Action::InspectSync,
            sync,
            format!(
                "the next sync would report `{}` in {} as `{}`; preview it to see what blocks it",
                item.server,
                item.harness.as_str(),
                item.operation.as_str()
            ),
        )
        .about(&item.server);
    }
    // 5.
    if let Some(item) = first_by(&summary.held, held_key) {
        let why = match (item.reason, item.source.as_deref()) {
            (HoldReason::SourceUnavailable, Some(source)) => format!(
                "source `{source}` is unavailable and could change the result (source_unavailable)"
            ),
            (HoldReason::SourceUnavailable, None) => {
                "an unavailable source could change the result (source_unavailable)".to_owned()
            }
            _ => "its highest-priority definition is invalid (invalid_winner)".to_owned(),
        };
        return Advice::new(
            Action::Resolve,
            render(SuggestedCommand::Resolve),
            format!(
                "`{}` is held: {why}; resolve names the file and the problem",
                item.server
            ),
        )
        .about(&item.server);
    }
    // 6.
    let unoffered = |similar: bool| {
        summary
            .not_offered
            .iter()
            .filter(|item| item.typo == similar)
            .cloned()
            .collect::<Vec<_>>()
    };
    if let Some(item) = first_by(&unoffered(true), unoffered_key) {
        return Advice::new(
            Action::CheckName,
            render(SuggestedCommand::Unselect(&item.server)),
            format!(
                "no source offers the selected `{}`{}; preview removing the selection, then select the intended name",
                item.server,
                did_you_mean(&item.suggestions)
            ),
        )
        .about(&item.server);
    }
    // 7.
    if let Some(item) = first_by(&summary.pending_approval, held_key) {
        let command = render(SuggestedCommand::Approve {
            server: &item.server,
            source: item.source.as_deref(),
        });
        return Advice::new(
            Action::Approve,
            command,
            format!(
                "`{}` waits for approval{}; preview its approval view and audit findings",
                item.server,
                item.source
                    .as_deref()
                    .map_or_else(String::new, |source| format!(
                        " from inherited Dalo source `{source}`"
                    ))
            ),
        )
        .about(&item.server);
    }
    // 8.
    if let Some(item) = first_by(&summary.risk_not_accepted, held_key) {
        // In prose only when it prints as itself on one line; the text
        // output escapes the reason, and an escaped copy is another path.
        let template = match render(SuggestedCommand::AcceptRisk(&item.server)) {
            Some(template) if crate::term::printable_command(&template).is_some() => {
                format!(", then preview `{template}` with your own reason")
            }
            Some(_) => format!(
                ", then accept them with your own reason {}",
                crate::term::UNPRINTABLE_COMMAND
            ),
            None => ", then accept them with your own reason".to_owned(),
        };
        return Advice::new(
            Action::AcceptRisk,
            None,
            format!(
                "the audit findings of `{}` are not accepted; review them{template}",
                item.server
            ),
        )
        .about(&item.server);
    }
    // 9.
    if let Some(item) = first_by(&summary.sync, operated_key) {
        let what = match item.operation {
            Operation::Vanished => "re-add the vanished entry".to_owned(),
            Operation::Orphaned => "drop the record of the orphaned entry".to_owned(),
            operation => operation.as_str().to_owned(),
        };
        return Advice::new(
            Action::Sync,
            sync,
            format!(
                "the next sync would {what} `{}` in {}; preview it",
                item.server,
                item.harness.as_str()
            ),
        )
        .about(&item.server);
    }
    if let Some(item) = first_by(&summary.permission_rules, located_key) {
        return Advice::new(
            Action::Sync,
            sync,
            format!(
                "the next sync would re-add missing `deny` or `ask` permission rules of `{}` in {}; preview it",
                item.server,
                item.harness.as_str()
            ),
        )
        .about(&item.server);
    }
    // 10.
    if let Some(item) = summary
        .missing
        .iter()
        .min_by(|a, b| a.server.cmp(&b.server))
    {
        return Advice::new(
            Action::SetVariables,
            None,
            format!(
                "`{}` reads {}, unset or empty in this shell; only this shell was checked, and a harness launched from a GUI can see a different environment",
                item.server,
                item.variables.join(", ")
            ),
        )
        .about(&item.server);
    }
    // 11.
    if let Some(item) = first_by(&unoffered(false), unoffered_key) {
        return Advice::new(
            Action::NotOffered,
            render(SuggestedCommand::SourceList),
            format!(
                "no source offers the selected `{}` yet; add or refresh the source that offers it, or unselect it",
                item.server
            ),
        )
        .about(&item.server);
    }
    // Rules 12 to 14 need an empty selection, so rules 15 and 16 are
    // checked here.
    if summary.selected {
        // 15.
        if !summary.absent.is_empty() {
            let names: Vec<&str> = summary
                .absent
                .iter()
                .map(|harness| harness.as_str())
                .collect();
            return Advice::new(
                Action::Doctor,
                render(SuggestedCommand::Doctor),
                format!(
                    "no harness the selected servers target is present ({}); check that it is installed and on PATH",
                    names.join(", ")
                ),
            );
        }
        // 16.
        return Advice::new(Action::None, None, "nothing to do".to_owned());
    }
    // 12.
    if !summary.offering.is_empty() {
        let (command, reason) = match summary.offering.as_slice() {
            [only] => (
                render(SuggestedCommand::SelectAll(only)),
                format!("nothing is selected yet, and source `{only}` offers servers"),
            ),
            several => (
                render(SuggestedCommand::SourceList),
                format!(
                    "nothing is selected yet, and {} sources offer servers; pick one",
                    several.len()
                ),
            ),
        };
        return Advice::new(Action::Select, command, reason);
    }
    // 13.
    let facts = inventory().unwrap_or_default();
    if let Some(item) = first_by(&facts.adoptable, located_key) {
        let harness = item.harness.as_str();
        return Advice::new(
            Action::Adopt,
            render(SuggestedCommand::Adopt {
                harness: item.harness,
                server: &item.server,
            }),
            format!(
                "nothing is selected or offered yet, and the {harness} entry `{}` can be taken over; preview the adoption",
                item.server
            ),
        )
        .about(&item.server);
    }
    // 14.
    let mut reason = "nothing is selected, offered or adoptable yet. See docs/reference.md#dalo-mcp to add a source.".to_owned();
    if facts.project_entries {
        reason.push_str(&match render(SuggestedCommand::Inventory) {
            Some(command) if crate::term::printable_command(&command).is_some() => {
                format!(" This project's entries are listed by `{command}`")
            }
            Some(_) => format!(
                " This project's entries are listed by the inventory command {}",
                crate::term::UNPRINTABLE_COMMAND
            ),
            None => " This project's entries are listed by the inventory command".to_owned(),
        });
    }
    Advice::new(Action::AddSource, None, reason)
}

/// Reduces the status, the resolution and the offered names to the facts
/// the rules read.
fn summarize(
    status: &Status,
    resolution: &Resolution,
    offered: &BTreeMap<String, Vec<String>>,
    selected: bool,
) -> Summary {
    let mut summary = Summary {
        initialized: status.initialized,
        selected,
        offering: offered
            .iter()
            .filter(|(_, names)| !names.is_empty())
            .map(|(id, _)| id.clone())
            .collect(),
        ..Summary::default()
    };
    let mut missing: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for harness in &status.harnesses {
        if matches!(
            harness.state,
            LocationState::Failed | LocationState::LocationChanged | LocationState::Unsupported
        ) {
            summary.locations.push(LocationIssue {
                harness: harness.harness,
                file: harness
                    .file
                    .as_ref()
                    .map(|file| file.to_string_lossy().into_owned()),
                state: harness.state,
                code: harness.error.as_ref().map(Error::reason),
            });
        }
        for entry in &harness.entries {
            let located = || Located {
                server: entry.name.clone(),
                harness: harness.harness,
            };
            if entry.recorded == RecordedState::Pending {
                summary.pending.push(located());
            }
            let operated = |operation| Operated {
                server: entry.name.clone(),
                harness: harness.harness,
                operation,
            };
            match entry.operation {
                Some(Operation::Drift) => summary.drift.push(located()),
                Some(
                    operation @ (Operation::Collision
                    | Operation::IdenticalCollision
                    | Operation::Blocked
                    | Operation::Unsupported),
                ) => summary.inspect.push(operated(operation)),
                Some(
                    operation @ (Operation::Add
                    | Operation::Update
                    | Operation::Remove
                    | Operation::Vanished
                    | Operation::Orphaned),
                ) => summary.sync.push(operated(operation)),
                _ => {}
            }
            if matches!(
                &entry.permission_rules,
                Some(PermissionRules::Missing(rules)) if !rules.is_empty()
            ) {
                summary.permission_rules.push(located());
            }
            missing
                .entry(entry.name.as_str())
                .or_default()
                .extend(entry.missing_variables.iter().map(String::as_str));
        }
    }
    summary.missing = missing
        .into_iter()
        .filter(|(_, variables)| !variables.is_empty())
        .map(|(server, variables)| Missing {
            server: server.to_owned(),
            variables: variables.into_iter().map(str::to_owned).collect(),
        })
        .collect();
    let all_offered: BTreeSet<&str> = offered.values().flatten().map(String::as_str).collect();
    for server in &resolution.servers {
        let held = || Held {
            server: server.name.clone(),
            reason: server.reason.unwrap_or(HoldReason::InvalidWinner),
            source: server.source.clone(),
        };
        match (server.status, server.reason) {
            (Resolved::NotOffered, _) => summary.not_offered.push(Unoffered {
                server: server.name.clone(),
                suggestions: suggest(&server.name, &all_offered),
                typo: all_offered
                    .iter()
                    .any(|candidate| likely_typo(&server.name, candidate)),
            }),
            (Resolved::Hold, Some(HoldReason::InvalidWinner | HoldReason::SourceUnavailable)) => {
                summary.held.push(held())
            }
            (Resolved::Hold, Some(HoldReason::PendingApproval)) => {
                summary.pending_approval.push(held());
            }
            (Resolved::Hold, Some(HoldReason::RiskNotAccepted)) => {
                summary.risk_not_accepted.push(held());
            }
            _ => {}
        }
    }
    // The user-scope locations of the harnesses a resolved selection targets.
    let targeted: Vec<_> = status
        .harnesses
        .iter()
        .filter(|location| {
            resolution.servers.iter().any(|server| {
                matches!(server.status, Resolved::Resolved)
                    && server.harnesses.contains(location.harness)
            })
        })
        .collect();
    if !targeted.is_empty()
        && targeted
            .iter()
            .all(|location| location.state == LocationState::NotPresent)
    {
        let mut absent: Vec<Harness> = targeted.iter().map(|location| location.harness).collect();
        absent.sort();
        absent.dedup();
        summary.absent = absent;
    }
    summary
}

/// The inventory facts of rule 13 and 14; `None` when the inventory cannot
/// be built (its warnings are dropped, `status` already reported them).
fn inventory_facts(paths: &StorePaths, env: &Environment) -> Option<InventoryFacts> {
    let inventory =
        inventory::build(paths, env, &InventoryOptions::default(), &mut Vec::new()).ok()?;
    let mut facts = InventoryFacts::default();
    for harness in &inventory.harnesses {
        for scope in &harness.scopes {
            match scope.scope {
                DiscoveredScope::User => facts.adoptable.extend(
                    scope
                        .entries
                        .iter()
                        .filter(|entry| entry.class == Class::Unmanaged)
                        .filter(|entry| is_valid_name(&entry.name))
                        .map(|entry| Located {
                            server: entry.name.clone(),
                            harness: harness.harness,
                        }),
                ),
                DiscoveredScope::Project { .. } => {
                    facts.project_entries |= !scope.entries.is_empty();
                }
                DiscoveredScope::Local { .. } => {}
            }
        }
    }
    Some(facts)
}

/// `dalo mcp`, with the user's own `--store` shell-quoted; `None` when that
/// path is not valid UTF-8, so no command can carry it.
///
/// The standard store, `~/.dalo`, needs no flag as long as a bare `dalo mcp`
/// selects it here: `dalo mcp` never discovers a project store, but
/// `DALO_STORE` redirects it, so with `DALO_STORE` naming another store the
/// command keeps `--global`. Any other store keeps `--store`, also one that
/// only `DALO_STORE` selects: the command may run in a terminal without it.
pub(super) fn invocation(store_flag: Option<&Path>, env: &Environment) -> Option<String> {
    use crate::store::comparable_path;
    let standard = env
        .home()
        .ok()
        .map(|home| home.join(crate::store::DEFAULT_STORE_DIR));
    let same =
        |a: Option<&Path>, b: &Path| a.is_some_and(|a| comparable_path(a) == comparable_path(b));
    // The store a command without a store flag selects in this environment,
    // resolved the way the CLI resolves `DALO_STORE`: canonicalized, not
    // lexically normalized, so `jump/../.dalo` follows the symlink `jump`.
    let bare = match env.dalo_store.as_deref() {
        Some(store) => crate::store::expand_home(Path::new(store), || env.home())
            .ok()
            .and_then(|store| {
                crate::store::absolute_path_from(&store, || {
                    env.cwd
                        .clone()
                        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
                })
                .ok()
            }),
        None => standard.clone(),
    };
    match store_flag {
        None => Some("dalo mcp".to_owned()),
        Some(path) if same(standard.as_deref(), path) => Some(if same(bare.as_deref(), path) {
            "dalo mcp".to_owned()
        } else {
            "dalo --global mcp".to_owned()
        }),
        Some(path) => path
            .to_str()
            .map(|path| format!("dalo --store {} mcp", shell_quote_argument(path))),
    }
}

/// `<invocation> <words>`, with ` --target <target>` for a targeted
/// command: the one place a suggested `dalo mcp` command is put together.
fn compose(invocation: &str, words: &str, target: Option<&str>) -> String {
    let mut command = format!("{invocation} {words}");
    if let Some(target) = target {
        command.push_str(&format!(" --target {}", shell_quote_argument(target)));
    }
    command
}

/// The commands a report suggests: `dalo mcp` with the user's store flag
/// (see [`invocation`]) and, for a report on a selected target, its
/// `--target`, so a command acts on the target the finding is about and not
/// on the default one. Every `dalo mcp` command a report, notice or hint
/// prints is built here.
///
/// [`Recovery::command`] gives the raw command, for a JSON field that keeps
/// it as it is; [`Recovery::hint`] gives it for prose, only when it prints
/// as itself on one line ([`crate::term::printable_command`]), so a store
/// path with a newline cannot forge a line and an escaped copy, which is
/// another path, is never offered to paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    /// `None` when no command can carry the store flag (a store path that
    /// is not valid UTF-8).
    invocation: Option<String>,
    target: Option<String>,
}

impl Default for Recovery {
    /// A bare `dalo mcp` on the default targets.
    fn default() -> Self {
        Self {
            invocation: Some("dalo mcp".to_owned()),
            target: None,
        }
    }
}

impl Recovery {
    /// The commands for the store `store_flag` names (`None` without a
    /// store flag) and, for a report on a selected target, that `target`.
    pub(crate) fn new(
        store_flag: Option<&Path>,
        env: &Environment,
        target: Option<&crate::mcp::target::Target>,
    ) -> Self {
        Self {
            invocation: invocation(store_flag, env),
            target: target.map(|target| target.id.clone()),
        }
    }

    /// The same store on the default targets, for a command that does not
    /// take `--target` (`approve`, `accept-risk`, `source list`) or for a
    /// report that is not on one target.
    #[must_use]
    pub(crate) fn untargeted(&self) -> Self {
        self.for_target(None)
    }

    /// The same store on `target`, for a run that reports on several
    /// targets one at a time.
    #[must_use]
    pub(crate) fn for_target(&self, target: Option<&crate::mcp::target::Target>) -> Self {
        Self {
            invocation: self.invocation.clone(),
            target: target.map(|target| target.id.clone()),
        }
    }

    /// The same store on the target `id`, or the default targets for `None`.
    #[must_use]
    pub(crate) fn on_target(&self, id: Option<&str>) -> Self {
        Self {
            invocation: self.invocation.clone(),
            target: id.map(str::to_owned),
        }
    }

    /// `dalo mcp login` for `server` on `harness`, with the store flag and
    /// the target, raw: a flag-like name stays last, behind `--`, so the
    /// target goes before it. `None` when the store path cannot be carried.
    pub(crate) fn login(
        &self,
        harness: crate::mcp::config::Harness,
        server: &str,
    ) -> Option<String> {
        self.invocation().map(|invocation| {
            format!(
                "{invocation} {}",
                crate::mcp::login::start_words(self.target(), harness, server)
            )
        })
    }

    /// [`Recovery::login`] for prose, as [`Recovery::hint`] gives a command.
    pub(crate) fn login_hint(&self, harness: crate::mcp::config::Harness, server: &str) -> String {
        self.login(harness, server)
            .filter(|command| crate::term::printable_command(command).is_some())
            .map_or_else(
                || crate::term::UNPRINTABLE_COMMAND.to_owned(),
                |command| format!("`{command}`"),
            )
    }

    /// `dalo mcp` with the store flag, without words; `None` when the
    /// store path cannot be carried.
    pub(crate) fn invocation(&self) -> Option<&str> {
        self.invocation.as_deref()
    }

    /// The target the commands carry.
    pub(crate) fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    /// `dalo mcp <words>` with the store flag and the target, raw; `None`
    /// when the store path cannot be carried.
    pub(crate) fn command(&self, words: &str) -> Option<String> {
        self.invocation()
            .map(|invocation| compose(invocation, words, self.target()))
    }

    /// [`Recovery::command`] when it prints as itself on one line, `None`
    /// otherwise.
    pub(crate) fn printable(&self, words: &str) -> Option<String> {
        self.command(words)
            .filter(|command| crate::term::printable_command(command).is_some())
    }

    /// The command for prose: in backticks when [`Recovery::printable`]
    /// gives it, otherwise [`crate::term::UNPRINTABLE_COMMAND`].
    pub(crate) fn hint(&self, words: &str) -> String {
        self.printable(words).map_or_else(
            || crate::term::UNPRINTABLE_COMMAND.to_owned(),
            |command| format!("`{command}`"),
        )
    }
}

/// `dalo mcp <arguments>` for the Dalo store at `store_root`, as a core
/// command suggests it: with the store flag `dalo mcp` needs, never
/// `--project`, which `dalo mcp` refuses. `None` when the store path is not
/// valid UTF-8.
#[must_use]
pub fn core_command(store_root: &Path, env: &Environment, arguments: &str) -> Option<String> {
    invocation(Some(store_root), env).map(|invocation| format!("{invocation} {arguments}"))
}

/// What `dalo mcp next` asks the user to act on, for the core `dalo next`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreAttention {
    /// Why, as `dalo mcp next` says it.
    pub reason: String,
    /// The named target whose `dalo mcp next --target` holds the action;
    /// `None` for the default targets.
    pub target: Option<String>,
}

/// What `dalo mcp next` asks the user to act on, for the core `dalo next`.
///
/// The store gets the guard of `dalo mcp`: an `mcp/` subtree that resolves
/// outside its Dalo store is not inspected. The compact summary decides
/// next, without Git or a lock, whether there can be anything; only then
/// does the full `next` inspect the store and the team checkouts,
/// read-only: the default targets first, then each named target, each only
/// while it has a selection or a managed record. `None`
/// when the store is not initialized or is redirected, nothing waits, or
/// the next step only sets more up (selecting, adopting or adding a
/// source), which the core command does not push.
#[must_use]
pub fn core_attention(mcp_root: &Path, env: &Environment) -> Option<CoreAttention> {
    let identity = crate::mcp::target::identity;
    let parent = crate::store::StorePaths::new(identity(mcp_root.parent()?).ok()?);
    if identity(mcp_root).ok()? != parent.mcp.root {
        return None;
    }
    super::compact_summary(mcp_root, env)?.next_command?;
    used_targets(&StorePaths::new(mcp_root.to_owned()))
        .into_iter()
        .find_map(|target| {
            target_attention(mcp_root, env, target.as_deref())
                .map(|reason| CoreAttention { reason, target })
        })
}

/// The targets the core `next` inspects in full: the default targets
/// (`None`) and each named target, each only while it has a selection or
/// a managed record, so a harness profile Dalo MCP does not use cannot hold
/// up the core command. A store-level failure is not a target's: a store
/// whose targets or shared files (`config.toml`, `state.toml`,
/// `approvals.toml`, `bindings.toml`) cannot be read gives the default
/// targets, whose inspection reports the store error, also when nothing is
/// selected or managed yet.
fn used_targets(paths: &StorePaths) -> Vec<Option<String>> {
    use crate::mcp::target::{Registry, TargetState};
    if StoreView::load(paths, &mut Vec::new()).is_err() {
        return vec![None];
    }
    let Ok(registry) = Registry::load(paths) else {
        return vec![None];
    };
    let Ok(state) = TargetState::load(paths, &registry) else {
        return vec![None];
    };
    let used = |id: Option<&str>| {
        registry
            .view(id)
            .map_or(true, |view| !view.selections.is_empty())
            || !state.view(id).is_empty()
    };
    let named = registry
        .targets
        .values()
        .filter(|target| target.config_dir.is_some())
        .map(|target| Some(target.id.clone()));
    std::iter::once(None)
        .chain(named)
        .filter(|target| used(target.as_deref()))
        .collect()
}

/// The reason `dalo mcp next` gives for an action on `target` (the default
/// targets for `None`) that the core `dalo next` pushes.
fn target_attention(mcp_root: &Path, env: &Environment, target: Option<&str>) -> Option<String> {
    let cli = super::Cli {
        targets: target.map(str::to_owned).into_iter().collect(),
        all_targets: false,
        store: Some(mcp_root.to_owned()),
        json: true,
        dry_run: false,
        command: super::cli::Command::Next,
    };
    let mut out = Vec::new();
    if super::cli::execute(&cli, env, &mut out, &mut std::io::sink()).is_err() {
        return Some("dalo mcp next could not inspect the MCP store".to_owned());
    }
    let report: serde_json::Value = serde_json::from_slice(&out).ok()?;
    let data = match target {
        Some(_) => &report["targets"][0]["data"],
        None => &report,
    };
    let action = data["action"].as_str()?;
    let setup = [
        Action::None,
        Action::Init,
        Action::Select,
        Action::Adopt,
        Action::AddSource,
    ];
    if setup.iter().any(|setup| setup.as_str() == action) {
        return None;
    }
    Some(data["reason"].as_str().unwrap_or(action).to_owned())
}

/// Runs `next`: loads the store view and the snapshots once, builds the
/// status from them and reports the first matching rule (the inventory of
/// rule 13, when reached, loads the store again).
pub fn next(
    paths: &StorePaths,
    env: &Environment,
    store_flag: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Report> {
    let mut store = StoreView::load(paths, warnings)?;
    let mut snapshots = load_snapshots(paths, &store.config);
    remember_recorded_choices(paths, &mut store.config, &snapshots);
    let resolution = resolve_snapshots(
        &mut snapshots,
        &store.config,
        &store.config.selections,
        &store.approvals,
    );
    let status = build_from(
        paths,
        env,
        &StatusOptions::default(),
        &store,
        &resolution,
        warnings,
    );
    let mut offered: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for snapshot in &snapshots {
        offered
            .entry(snapshot.id.clone())
            .or_default()
            .extend(offered_names(snapshot));
    }
    let summary = summarize(
        &status,
        &resolution,
        &offered,
        !store.config.selections.is_empty(),
    );
    let recovery = Recovery::new(store_flag, env, paths.target.as_ref());
    let mut advice = decide(&summary, recovery.invocation(), recovery.target(), || {
        inventory_facts(paths, env)
    });
    advice.reason = crate::mcp::source::inherited::humanize(&store.config, &advice.reason);
    Ok(render(&advice))
}

/// The `next` report: `data` and the text form. The text escapes the
/// reason, which can quote a client path, and leaves out a command that
/// cannot be printed as itself on one line; the JSON keeps both raw.
fn render(advice: &Advice) -> Report {
    let reason = crate::mcp::output::escape_field(&advice.reason);
    let text = match advice.command.as_deref() {
        Some(command) => format!(
            "next: {}\nwhy: {reason}",
            crate::term::printable_command(command).unwrap_or(crate::term::UNPRINTABLE_COMMAND)
        ),
        None => format!("next: {reason}"),
    };
    Report::new(
        json!({
            "action": advice.action.as_str(),
            "command": advice.command,
            "reason": advice.reason,
            "server": advice.server,
        }),
        text,
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::mcp::adapter::Scope;
    use crate::mcp::config::HarnessSet;
    use crate::mcp::resolver::ServerResolution;
    use crate::mcp::status::{ActualState, DesiredState, EntryStatus, HarnessStatus, MissingRule};

    fn located(server: &str, harness: Harness) -> Located {
        Located {
            server: server.to_owned(),
            harness,
        }
    }

    fn operated(server: &str, harness: Harness, operation: Operation) -> Operated {
        Operated {
            server: server.to_owned(),
            harness,
            operation,
        }
    }

    fn held(server: &str, reason: HoldReason, source: Option<&str>) -> Held {
        Held {
            server: server.to_owned(),
            reason,
            source: source.map(str::to_owned),
        }
    }

    /// An unoffered selection; a likely typo when it has suggestions.
    fn unoffered(server: &str, suggestions: &[&str]) -> Unoffered {
        Unoffered {
            server: server.to_owned(),
            suggestions: suggestions.iter().map(|s| (*s).to_owned()).collect(),
            typo: !suggestions.is_empty(),
        }
    }

    fn issue(state: LocationState, code: Option<&'static str>) -> LocationIssue {
        LocationIssue {
            harness: Harness::Codex,
            file: Some("/h/.codex/config.toml".to_owned()),
            state,
            code,
        }
    }

    /// An initialized store with one selected server.
    fn base() -> Summary {
        Summary {
            initialized: true,
            selected: true,
            ..Summary::default()
        }
    }

    /// A summary where every rule from 2 to 11 and rule 15 matches.
    fn everything() -> Summary {
        Summary {
            initialized: true,
            pending: vec![located("p", Harness::Claude)],
            locations: vec![issue(LocationState::Failed, Some("harness_config_invalid"))],
            drift: vec![located("d", Harness::Codex)],
            inspect: vec![operated("c", Harness::Claude, Operation::Collision)],
            held: vec![held("h", HoldReason::InvalidWinner, Some("team"))],
            not_offered: vec![unoffered("githb", &["github"]), unoffered("ghost", &[])],
            pending_approval: vec![held("a", HoldReason::PendingApproval, Some("personal"))],
            risk_not_accepted: vec![held("r", HoldReason::RiskNotAccepted, Some("personal"))],
            sync: vec![operated("s", Harness::Codex, Operation::Add)],
            permission_rules: vec![located("q", Harness::Claude)],
            missing: vec![Missing {
                server: "m".to_owned(),
                variables: vec!["M_TOKEN".to_owned()],
            }],
            selected: true,
            offering: vec!["team".to_owned()],
            absent: vec![Harness::Codex],
        }
    }

    fn no_inventory() -> Option<InventoryFacts> {
        panic!("the inventory is read only for rule 13")
    }

    fn run(summary: &Summary) -> Advice {
        decide(summary, Some("dalo mcp"), None, no_inventory)
    }

    #[test]
    fn rules_should_apply_in_order() {
        // Remove the first matching fact each time; the next rule takes over.
        let mut summary = everything();
        let steps: [fn(&mut Summary); 13] = [
            |s| s.pending.clear(),
            |s| s.locations.clear(),
            |s| s.drift.clear(),
            |s| s.inspect.clear(),
            |s| s.held.clear(),
            |s| s.not_offered.retain(|item| !item.typo),
            |s| s.pending_approval.clear(),
            |s| s.risk_not_accepted.clear(),
            |s| s.sync.clear(),
            |s| s.permission_rules.clear(),
            |s| s.missing.clear(),
            |s| s.not_offered.clear(),
            |s| s.absent.clear(),
        ];
        let advice = run(&summary);
        let mut seen = vec![(advice.action, advice.server)];
        for step in steps {
            step(&mut summary);
            let advice = run(&summary);
            seen.push((advice.action, advice.server));
        }
        let expected = [
            (Action::Sync, Some("p")),
            (Action::Doctor, None),
            (Action::Doctor, Some("d")),
            (Action::InspectSync, Some("c")),
            (Action::Resolve, Some("h")),
            (Action::CheckName, Some("githb")),
            (Action::Approve, Some("a")),
            (Action::AcceptRisk, Some("r")),
            (Action::Sync, Some("s")),
            (Action::Sync, Some("q")),
            (Action::SetVariables, Some("m")),
            (Action::NotOffered, Some("ghost")),
            (Action::Doctor, None),
            (Action::None, None),
        ];
        let expected: Vec<(Action, Option<String>)> = expected
            .iter()
            .map(|(action, server)| (*action, server.map(str::to_owned)))
            .collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn an_uninitialized_store_should_come_first() {
        let mut summary = everything();
        summary.initialized = false;
        let advice = run(&summary);
        assert_eq!(advice.action, Action::Init);
        assert_eq!(advice.command.as_deref(), Some("dalo mcp init --dry-run"));
        assert_eq!(advice.server, None);
    }

    #[test]
    fn every_location_state_and_drift_should_lead_to_doctor() {
        for (state, code, text) in [
            (
                LocationState::Failed,
                Some("harness_config_invalid"),
                "could not be read (harness_config_invalid)",
            ),
            (LocationState::Failed, None, "could not be read;"),
            (
                LocationState::LocationChanged,
                None,
                "another file than /h/.codex/config.toml (location changed)",
            ),
            (
                LocationState::Unsupported,
                None,
                "has an entry root dalo mcp does not edit",
            ),
        ] {
            let summary = Summary {
                locations: vec![issue(state, code)],
                ..base()
            };
            let advice = run(&summary);
            assert_eq!(advice.action, Action::Doctor);
            assert_eq!(advice.command.as_deref(), Some("dalo mcp doctor"));
            assert!(advice.reason.contains(text), "{}", advice.reason);
        }
        let mut unresolved = issue(LocationState::Failed, None);
        unresolved.file = None;
        let summary = Summary {
            locations: vec![unresolved],
            ..base()
        };
        assert!(run(&summary).reason.contains("(unresolved)"));
        let summary = Summary {
            drift: vec![
                located("zeta", Harness::Codex),
                located("alpha", Harness::Claude),
            ],
            ..base()
        };
        let advice = run(&summary);
        assert_eq!(advice.server.as_deref(), Some("alpha"));
        assert!(advice.reason.contains("drift"));
    }

    #[test]
    fn inspect_sync_should_name_the_server_and_operation() {
        for operation in [
            Operation::Collision,
            Operation::IdenticalCollision,
            Operation::Blocked,
            Operation::Unsupported,
        ] {
            let summary = Summary {
                inspect: vec![operated("time", Harness::Claude, operation)],
                ..base()
            };
            let advice = run(&summary);
            assert_eq!(advice.action, Action::InspectSync);
            assert_eq!(advice.command.as_deref(), Some("dalo mcp sync --dry-run"));
            assert!(advice.reason.contains("`time` in claude"));
            assert!(advice.reason.contains(operation.as_str()));
        }
    }

    #[test]
    fn resolve_should_name_the_hold() {
        for (reason, source, text) in [
            (HoldReason::InvalidWinner, Some("team"), "invalid_winner"),
            (
                HoldReason::SourceUnavailable,
                Some("team"),
                "source `team` is unavailable",
            ),
            (HoldReason::SourceUnavailable, None, "an unavailable source"),
        ] {
            let summary = Summary {
                held: vec![held("bad", reason, source)],
                ..base()
            };
            let advice = run(&summary);
            assert_eq!(advice.action, Action::Resolve);
            assert_eq!(advice.command.as_deref(), Some("dalo mcp resolve"));
            assert!(advice.reason.contains(text), "{}", advice.reason);
        }
    }

    #[test]
    fn a_typo_selection_should_rank_early_and_a_deliberate_one_late() {
        let typo = Summary {
            not_offered: vec![unoffered("githb", &["github"])],
            sync: vec![operated("linear", Harness::Codex, Operation::Add)],
            ..base()
        };
        let advice = run(&typo);
        assert_eq!(advice.action, Action::CheckName);
        assert_eq!(
            advice.command.as_deref(),
            Some("dalo mcp unselect githb --dry-run")
        );
        assert!(advice.reason.contains("(did you mean `github`?)"));
        let deliberate = Summary {
            not_offered: vec![unoffered("later", &[])],
            sync: vec![operated("linear", Harness::Codex, Operation::Add)],
            ..base()
        };
        assert_eq!(run(&deliberate).action, Action::Sync);
        let alone = Summary {
            not_offered: vec![unoffered("later", &[])],
            ..base()
        };
        let advice = run(&alone);
        assert_eq!(advice.action, Action::NotOffered);
        assert_eq!(advice.command.as_deref(), Some("dalo mcp source list"));
        assert!(
            advice
                .reason
                .contains("no source offers the selected `later` yet")
        );
    }

    #[test]
    fn resolve_should_require_definition_and_risk_approval() {
        let summary = Summary {
            pending_approval: vec![held(
                "pinned",
                HoldReason::PendingApproval,
                Some("personal"),
            )],
            ..base()
        };
        let advice = run(&summary);
        assert_eq!(advice.action, Action::Approve);
        assert_eq!(
            advice.command.as_deref(),
            Some("dalo mcp approve pinned --source personal --dry-run")
        );
        let summary = Summary {
            pending_approval: vec![held("pinned", HoldReason::PendingApproval, None)],
            ..base()
        };
        assert_eq!(
            run(&summary).command.as_deref(),
            Some("dalo mcp approve pinned --dry-run")
        );
        let summary = Summary {
            risk_not_accepted: vec![held("risky", HoldReason::RiskNotAccepted, Some("personal"))],
            ..base()
        };
        let advice = run(&summary);
        assert_eq!(advice.action, Action::AcceptRisk);
        assert_eq!(advice.command, None);
        assert!(
            advice
                .reason
                .contains("`dalo mcp accept-risk risky --reason \"<why>\" --dry-run`"),
            "{}",
            advice.reason
        );
    }

    #[test]
    fn sync_should_name_each_operation() {
        for (operation, text) in [
            (Operation::Add, "would add `s` in codex"),
            (Operation::Update, "would update"),
            (Operation::Remove, "would remove"),
            (Operation::Vanished, "re-add the vanished entry"),
            (Operation::Orphaned, "drop the record of the orphaned entry"),
        ] {
            let summary = Summary {
                sync: vec![operated("s", Harness::Codex, operation)],
                ..base()
            };
            let advice = run(&summary);
            assert_eq!(advice.action, Action::Sync);
            assert_eq!(advice.command.as_deref(), Some("dalo mcp sync --dry-run"));
            assert!(advice.reason.contains(text), "{}", advice.reason);
        }
    }

    #[test]
    fn missing_variables_name_should_name_and_the_shell_caveat() {
        let summary = Summary {
            missing: vec![Missing {
                server: "github".to_owned(),
                variables: vec!["A".to_owned(), "B".to_owned()],
            }],
            ..base()
        };
        let advice = run(&summary);
        assert_eq!(advice.action, Action::SetVariables);
        assert_eq!(advice.command, None);
        assert!(advice.reason.contains("reads A, B"));
        assert!(advice.reason.contains("only this shell was checked"));
    }

    #[test]
    fn next_should_select_an_onboarding_action() {
        let empty = Summary {
            initialized: true,
            ..Summary::default()
        };
        // 12: one source, then several.
        let one = Summary {
            offering: vec!["examples".to_owned()],
            ..empty.clone()
        };
        let advice = run(&one);
        assert_eq!(advice.action, Action::Select);
        assert_eq!(
            advice.command.as_deref(),
            Some("dalo mcp select --all-from examples --dry-run")
        );
        let several = Summary {
            offering: vec!["a".to_owned(), "b".to_owned()],
            ..empty.clone()
        };
        let advice = run(&several);
        assert_eq!(advice.action, Action::Select);
        assert_eq!(advice.command.as_deref(), Some("dalo mcp source list"));
        // 13: the first adoptable entry by name.
        let advice = decide(&empty, Some("dalo mcp"), None, || {
            Some(InventoryFacts {
                adoptable: vec![
                    located("tasks", Harness::Codex),
                    located("github", Harness::Claude),
                    located("github", Harness::Codex),
                ],
                project_entries: true,
            })
        });
        assert_eq!(advice.action, Action::Adopt);
        assert_eq!(
            advice.command.as_deref(),
            Some("dalo mcp adopt codex:user:github")
        );
        // 14: nothing adoptable, with and without project entries, and an
        // inventory that cannot be built.
        let advice = decide(&empty, Some("dalo mcp"), None, || {
            Some(InventoryFacts {
                adoptable: Vec::new(),
                project_entries: true,
            })
        });
        assert_eq!(advice.action, Action::AddSource);
        assert_eq!(advice.command, None);
        assert!(advice.reason.contains("docs/reference.md#dalo-mcp"));
        assert!(advice.reason.contains("`dalo mcp inventory`"));
        let advice = decide(&empty, Some("dalo mcp"), None, || None);
        assert_eq!(advice.action, Action::AddSource);
        assert!(!advice.reason.contains("inventory"));
        // 16.
        assert_eq!(run(&base()).action, Action::None);
        assert_eq!(run(&base()).reason, "nothing to do");
    }

    #[test]
    fn several_servers_in_one_rule_should_pick_the_first_by_name() {
        let summary = Summary {
            pending: vec![
                located("b", Harness::Codex),
                located("a", Harness::Claude),
                located("a", Harness::Codex),
            ],
            ..base()
        };
        let advice = run(&summary);
        assert_eq!(advice.server.as_deref(), Some("a"));
        assert!(advice.reason.contains("to codex"), "{}", advice.reason);
        let summary = Summary {
            pending_approval: vec![
                held("zeta", HoldReason::PendingApproval, None),
                held("beta", HoldReason::PendingApproval, None),
            ],
            ..base()
        };
        assert_eq!(run(&summary).server.as_deref(), Some("beta"));
    }

    #[test]
    fn commands_carry_only_valid_should_name_and_the_store() {
        let quoted = invocation(
            Some(Path::new("my team's $(store)")),
            &Environment::default(),
        );
        let summary = Summary {
            sync: vec![operated("s", Harness::Codex, Operation::Add)],
            ..base()
        };
        assert_eq!(
            decide(&summary, quoted.as_deref(), None, no_inventory)
                .command
                .as_deref(),
            Some(r#"dalo --store 'my team'"'"'s $(store)' mcp sync --dry-run"#)
        );
        let summary = Summary {
            not_offered: vec![unoffered("Bad;name", &["bad-name"])],
            ..base()
        };
        let advice = run(&summary);
        assert_eq!(advice.action, Action::CheckName);
        assert_eq!(advice.command, None);
        let summary = Summary {
            pending_approval: vec![held("ok", HoldReason::PendingApproval, Some("x y"))],
            ..base()
        };
        assert_eq!(run(&summary).command, None);
        let summary = Summary {
            risk_not_accepted: vec![held("x;y", HoldReason::RiskNotAccepted, None)],
            ..base()
        };
        assert!(!run(&summary).reason.contains("--reason"));
        let summary = Summary {
            offering: vec!["Bad".to_owned()],
            initialized: true,
            ..Summary::default()
        };
        assert_eq!(run(&summary).command, None);
        let env = Environment {
            home: Some("/home/me".into()),
            ..Environment::default()
        };
        assert_eq!(invocation(None, &env).as_deref(), Some("dalo mcp"));
        assert_eq!(
            invocation(Some(Path::new("/my store/it's")), &env).as_deref(),
            Some(r#"dalo --store '/my store/it'"'"'s' mcp"#)
        );
        // The standard store needs no flag.
        assert_eq!(
            invocation(Some(Path::new("/home/me/.dalo")), &env).as_deref(),
            Some("dalo mcp")
        );
        // Unless `DALO_STORE` sends a bare `dalo mcp` elsewhere.
        let redirected = |store: &str| Environment {
            dalo_store: Some(store.into()),
            cwd: Some("/work".into()),
            ..env.clone()
        };
        for (store, expected) in [
            ("/tmp/other", "dalo --global mcp"),
            ("other", "dalo --global mcp"),
            ("~/.dalo", "dalo mcp"),
            ("/home/me/.dalo/", "dalo mcp"),
        ] {
            assert_eq!(
                invocation(Some(Path::new("/home/me/.dalo")), &redirected(store)).as_deref(),
                Some(expected),
                "{store}"
            );
        }
        // A store only `DALO_STORE` selects stays named.
        assert_eq!(
            invocation(Some(Path::new("/tmp/other")), &redirected("/tmp/other")).as_deref(),
            Some("dalo --store /tmp/other mcp")
        );
    }

    /// A reason quoting a client path (`CODEX_HOME`) and a command carrying
    /// a store path cannot forge lines of the text; the JSON keeps both raw.
    #[test]
    fn render_should_escape_the_reason_and_leave_out_an_unprintable_command() {
        let reason = "fix /tmp/codex\n\u{1b}[2Knext: forged".to_owned();
        let command = "dalo --store '/tmp/a\nnext: forged' mcp sync --dry-run".to_owned();
        let report = render(&Advice::new(
            Action::Sync,
            Some(command.clone()),
            reason.clone(),
        ));
        assert_eq!(
            report.text,
            "next: (no copyable command for this store path)\n\
             why: fix /tmp/codex\\n\\u{1b}[2Knext: forged"
        );
        assert_eq!(report.data["reason"], reason.as_str());
        assert_eq!(report.data["command"], command.as_str());
        let report = render(&Advice::new(Action::None, None, reason));
        assert_eq!(report.text, "next: fix /tmp/codex\\n\\u{1b}[2Knext: forged");
    }

    /// The CLI canonicalizes `DALO_STORE`, so `jump/../.dalo` with `jump` a
    /// symlink elsewhere selects a store next to the symlink's target, not
    /// the standard store a lexical `..` would name.
    #[test]
    fn a_dalo_store_through_a_symlink_should_keep_the_global_flag() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let home = root.join("home");
        let standard = home.join(crate::store::DEFAULT_STORE_DIR);
        std::fs::create_dir_all(&standard).unwrap();
        let elsewhere = root.join("elsewhere/deep");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::create_dir_all(root.join("elsewhere/.dalo")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, home.join("jump")).unwrap();
        let env = Environment {
            home: Some(home.clone().into_os_string()),
            cwd: Some(home),
            dalo_store: Some("jump/../.dalo".into()),
            ..Environment::default()
        };
        assert_eq!(
            invocation(Some(&standard), &env).as_deref(),
            Some("dalo --global mcp")
        );
        // A plain relative `DALO_STORE` naming the standard store drops it.
        let env = Environment {
            dalo_store: Some(".dalo".into()),
            ..env
        };
        assert_eq!(
            invocation(Some(&standard), &env).as_deref(),
            Some("dalo mcp")
        );
    }

    #[test]
    fn an_unprintable_store_path_should_drop_every_command_and_template() {
        let invocation = {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            invocation(
                Some(Path::new(OsStr::from_bytes(b"/tmp/store-\xff"))),
                &Environment::default(),
            )
        };
        assert!(invocation.is_none());
        let invocation = invocation.as_deref();
        let summary = Summary {
            risk_not_accepted: vec![held("risky", HoldReason::RiskNotAccepted, Some("personal"))],
            ..base()
        };
        let advice = decide(&summary, invocation, None, no_inventory);
        assert_eq!(advice.action, Action::AcceptRisk);
        assert_eq!(advice.command, None);
        assert!(!advice.reason.contains("dalo mcp"), "{}", advice.reason);
        assert!(
            advice
                .reason
                .ends_with("review them, then accept them with your own reason"),
            "{}",
            advice.reason
        );
        let summary = Summary {
            sync: vec![operated("s", Harness::Codex, Operation::Add)],
            ..base()
        };
        let advice = decide(&summary, invocation, None, no_inventory);
        assert_eq!((advice.action, advice.command), (Action::Sync, None));
        let empty = Summary {
            initialized: true,
            ..Summary::default()
        };
        let advice = decide(&empty, invocation, None, || {
            Some(InventoryFacts {
                adoptable: Vec::new(),
                project_entries: true,
            })
        });
        assert_eq!(advice.action, Action::AddSource);
        assert!(!advice.reason.contains("dalo mcp"), "{}", advice.reason);
        assert!(
            advice
                .reason
                .ends_with("This project's entries are listed by the inventory command"),
            "{}",
            advice.reason
        );
        let advice = decide(&empty, invocation, None, || {
            Some(InventoryFacts {
                adoptable: vec![located("github", Harness::Codex)],
                project_entries: false,
            })
        });
        assert_eq!((advice.action, advice.command), (Action::Adopt, None));
    }

    /// A store path with a line break gives commands that do not print as
    /// themselves: the reason names none, so its escaped copy (another
    /// path) is never offered to paste.
    #[test]
    fn a_store_path_with_a_line_break_should_keep_commands_out_of_the_reason() {
        let invocation = Some("dalo --store '/tmp/a\nnext: forged' mcp");
        let summary = Summary {
            risk_not_accepted: vec![held("risky", HoldReason::RiskNotAccepted, Some("personal"))],
            ..base()
        };
        let advice = decide(&summary, invocation, None, no_inventory);
        assert_eq!(advice.action, Action::AcceptRisk);
        assert!(!advice.reason.contains("--store"), "{}", advice.reason);
        assert!(
            advice.reason.ends_with(&format!(
                "then accept them with your own reason {}",
                crate::term::UNPRINTABLE_COMMAND
            )),
            "{}",
            advice.reason
        );
        let empty = Summary {
            initialized: true,
            ..Summary::default()
        };
        let advice = decide(&empty, invocation, None, || {
            Some(InventoryFacts {
                adoptable: Vec::new(),
                project_entries: true,
            })
        });
        assert_eq!(advice.action, Action::AddSource);
        assert!(!advice.reason.contains("--store"), "{}", advice.reason);
        assert!(
            advice.reason.ends_with(crate::term::UNPRINTABLE_COMMAND),
            "{}",
            advice.reason
        );
        let text = render(&advice).text;
        assert!(!text.contains("\\n"), "{text}");
    }

    /// `login` hints carry the store flag and the target, and keep a
    /// flag-like name last, behind `--`.
    #[test]
    fn login_hints_should_name_the_store_and_the_target() {
        let recovery = Recovery {
            invocation: Some("dalo --store /tmp/s mcp".to_owned()),
            target: None,
        };
        assert_eq!(
            recovery.login_hint(Harness::Claude, "linear"),
            "`dalo --store /tmp/s mcp login linear --provider claude`"
        );
        let work = recovery.on_target(Some("work"));
        assert_eq!(
            work.login(Harness::Claude, "linear").as_deref(),
            Some("dalo --store /tmp/s mcp login linear --provider claude --target work")
        );
        assert_eq!(
            work.login(Harness::Claude, "-x").as_deref(),
            Some("dalo --store /tmp/s mcp login --provider claude --target work -- -x")
        );
        let unprintable = Recovery {
            invocation: Some("dalo --store '/tmp/a\nb' mcp".to_owned()),
            target: None,
        };
        assert_eq!(
            unprintable.login_hint(Harness::Codex, "linear"),
            crate::term::UNPRINTABLE_COMMAND
        );
        let none = Recovery {
            invocation: None,
            target: None,
        };
        assert_eq!(none.login(Harness::Codex, "linear"), None);
    }

    fn entry(name: &str, recorded: RecordedState, operation: Option<Operation>) -> EntryStatus {
        EntryStatus {
            credential_binding: None,
            policy_ownership: None,
            local_policy: None,
            revocation_blocked: false,
            management_notices: Vec::new(),
            name: name.to_owned(),
            desired: DesiredState::Resolved,
            reason: None,
            source: None,
            recorded,
            adopted_from: None,
            vanish_count: 0,
            actual: ActualState::Present,
            hash: None,
            display_hash: None,
            operation,
            missing_variables: Vec::new(),
            login: None,
            permission_rules: None,
        }
    }

    fn status_of(state: LocationState, entries: Vec<EntryStatus>) -> Status {
        Status {
            store: PathBuf::from("/s"),
            initialized: true,
            display_hashes: false,
            auth: false,
            harnesses: vec![HarnessStatus {
                harness: Harness::Codex,
                scope: Scope::User,
                file: Some(PathBuf::from("/h/.codex/config.toml")),
                state,
                error: None,
                notices: Vec::new(),
                entries,
            }],
            missing_variables: Vec::new(),
            notices: Vec::new(),
        }
    }

    fn resolved_as(
        name: &str,
        status: Resolved,
        reason: Option<HoldReason>,
        source: Option<&str>,
    ) -> ServerResolution {
        ServerResolution {
            name: name.to_owned(),
            status,
            reason,
            source: source.map(str::to_owned),
            file: None,
            harnesses: HarnessSet::All,
            definition: None,
            gated: None,
        }
    }

    #[test]
    fn summarize_should_map_status_and_resolution_to_the_rules() {
        let read = |entries| status_of(LocationState::Read, entries);
        let operation =
            |name: &str, operation| read(vec![entry(name, RecordedState::Owned, Some(operation))]);
        let resolution = |servers| Resolution {
            servers,
            problems: Vec::new(),
        };
        let cases = [
            (
                "pending record",
                read(vec![entry("p", RecordedState::Pending, None)]),
                Vec::new(),
                Action::Sync,
                "a write of `p` to codex was interrupted",
            ),
            (
                "vanished",
                operation("v", Operation::Vanished),
                Vec::new(),
                Action::Sync,
                "re-add the vanished entry `v`",
            ),
            (
                "orphaned",
                operation("o", Operation::Orphaned),
                Vec::new(),
                Action::Sync,
                "drop the record of the orphaned entry `o`",
            ),
            (
                "identical collision",
                operation("i", Operation::IdenticalCollision),
                Vec::new(),
                Action::InspectSync,
                "as `identical_collision`",
            ),
            (
                "blocked",
                operation("b", Operation::Blocked),
                Vec::new(),
                Action::InspectSync,
                "as `blocked`",
            ),
            (
                "unsupported",
                operation("u", Operation::Unsupported),
                Vec::new(),
                Action::InspectSync,
                "as `unsupported`",
            ),
            (
                "source unavailable",
                read(Vec::new()),
                vec![resolved_as(
                    "h",
                    Resolved::Hold,
                    Some(HoldReason::SourceUnavailable),
                    Some("team"),
                )],
                Action::Resolve,
                "source `team` is unavailable",
            ),
            (
                "location changed",
                status_of(LocationState::LocationChanged, Vec::new()),
                Vec::new(),
                Action::Doctor,
                "(location changed)",
            ),
            (
                "unchanged",
                operation("n", Operation::Unchanged),
                Vec::new(),
                Action::None,
                "nothing to do",
            ),
            (
                "missing permission rule",
                read(vec![EntryStatus {
                    credential_binding: None,
                    permission_rules: Some(PermissionRules::Missing(vec![MissingRule {
                        array: "deny",
                        rule: "mcp__r__delete".to_owned(),
                    }])),
                    ..entry("r", RecordedState::Owned, Some(Operation::Unchanged))
                }]),
                Vec::new(),
                Action::Sync,
                "re-add missing `deny` or `ask` permission rules of `r`",
            ),
            (
                "present permission rules",
                read(vec![EntryStatus {
                    credential_binding: None,
                    permission_rules: Some(PermissionRules::Ok),
                    ..entry("r", RecordedState::Owned, Some(Operation::Unchanged))
                }]),
                Vec::new(),
                Action::None,
                "nothing to do",
            ),
        ];
        for (case, status, servers, action, text) in cases {
            let summary = summarize(&status, &resolution(servers), &BTreeMap::new(), true);
            let advice = run(&summary);
            assert_eq!(advice.action, action, "{case}: {}", advice.reason);
            assert!(advice.reason.contains(text), "{case}: {}", advice.reason);
        }
    }

    #[test]
    fn absent_targeted_harnesses_should_lead_to_doctor() {
        let summary = Summary {
            absent: vec![Harness::Claude, Harness::Codex],
            ..base()
        };
        let advice = run(&summary);
        assert_eq!(advice.action, Action::Doctor);
        assert_eq!(advice.command.as_deref(), Some("dalo mcp doctor"));
        assert_eq!(advice.server, None);
        assert_eq!(
            advice.reason,
            "no harness the selected servers target is present (claude, codex); check that it is installed and on PATH"
        );
        assert_eq!(decide(&summary, None, None, no_inventory).command, None);
        // Nothing selected: the onboarding rules apply instead.
        let unselected = Summary {
            selected: false,
            offering: vec!["team".to_owned()],
            ..summary
        };
        assert_eq!(run(&unselected).action, Action::Select);
    }

    fn status_with(locations: &[(Harness, LocationState)]) -> Status {
        let mut status = status_of(LocationState::Read, Vec::new());
        status.harnesses = locations
            .iter()
            .map(|(harness, state)| HarnessStatus {
                harness: *harness,
                scope: Scope::User,
                file: None,
                state: *state,
                error: None,
                notices: Vec::new(),
                entries: Vec::new(),
            })
            .collect();
        status
    }

    #[test]
    fn summarize_should_find_targeted_harnesses_that_are_not_present() {
        use LocationState::{NotPresent, Read};
        let only = |harness| HarnessSet::Only([harness].into());
        let cases = [
            (
                "every harness absent",
                [(Harness::Claude, NotPresent), (Harness::Codex, NotPresent)],
                HarnessSet::All,
                vec![Harness::Claude, Harness::Codex],
            ),
            (
                "one harness present",
                [(Harness::Codex, Read), (Harness::Claude, NotPresent)],
                HarnessSet::All,
                Vec::new(),
            ),
            (
                "restricted to a present harness",
                [(Harness::Claude, NotPresent), (Harness::Codex, Read)],
                only(Harness::Codex),
                Vec::new(),
            ),
            (
                "restricted to an absent harness",
                [(Harness::Claude, Read), (Harness::Codex, NotPresent)],
                only(Harness::Codex),
                vec![Harness::Codex],
            ),
        ];
        for (case, locations, harnesses, absent) in cases {
            let mut server = resolved_as("github", Resolved::Resolved, None, Some("local"));
            server.harnesses = harnesses;
            let resolution = Resolution {
                servers: vec![server],
                problems: Vec::new(),
            };
            let summary = summarize(
                &status_with(&locations),
                &resolution,
                &BTreeMap::new(),
                true,
            );
            assert_eq!(summary.absent, absent, "{case}");
            let expected = if absent.is_empty() {
                Action::None
            } else {
                Action::Doctor
            };
            assert_eq!(run(&summary).action, expected, "{case}");
        }
        // Held selections and an empty selection target nothing.
        let both = [(Harness::Claude, NotPresent), (Harness::Codex, NotPresent)];
        let held = Resolution {
            servers: vec![resolved_as(
                "pinned",
                Resolved::Hold,
                Some(HoldReason::PendingApproval),
                Some("personal"),
            )],
            problems: Vec::new(),
        };
        let summary = summarize(&status_with(&both), &held, &BTreeMap::new(), true);
        assert!(summary.absent.is_empty());
        assert_eq!(run(&summary).action, Action::Approve);
        let empty = Resolution {
            servers: Vec::new(),
            problems: Vec::new(),
        };
        let summary = summarize(&status_with(&both), &empty, &BTreeMap::new(), false);
        assert!(summary.absent.is_empty());
        assert_eq!(
            decide(&summary, Some("dalo mcp"), None, || None).action,
            Action::AddSource
        );
    }

    #[test]
    fn only_a_likely_typo_should_rank_early() {
        let offered: BTreeMap<String, Vec<String>> = [(
            "team".to_owned(),
            vec!["github".to_owned(), "linear".to_owned()],
        )]
        .into();
        let status = status_of(
            LocationState::Read,
            vec![entry("linear", RecordedState::None, Some(Operation::Add))],
        );
        for (selected, action, suggestion) in [
            ("githb", Action::CheckName, "github"),
            ("lniear", Action::CheckName, "linear"),
            ("linear2", Action::Sync, "linear"),
            ("github-enterprise", Action::Sync, "github"),
        ] {
            let resolution = Resolution {
                servers: vec![
                    resolved_as(selected, Resolved::NotOffered, None, None),
                    resolved_as("linear", Resolved::Resolved, None, Some("team")),
                ],
                problems: Vec::new(),
            };
            let summary = summarize(&status, &resolution, &offered, true);
            // The suggestions keep the full rule either way.
            assert_eq!(
                summary.not_offered[0].suggestions,
                [suggestion],
                "{selected}"
            );
            assert_eq!(run(&summary).action, action, "{selected}");
        }
        // Without the pending sync, the deliberate selections fall to
        // rule 11.
        let status = status_of(LocationState::Read, Vec::new());
        for selected in ["linear2", "github-enterprise"] {
            let resolution = Resolution {
                servers: vec![resolved_as(selected, Resolved::NotOffered, None, None)],
                problems: Vec::new(),
            };
            let advice = run(&summarize(&status, &resolution, &offered, true));
            assert_eq!(advice.action, Action::NotOffered, "{selected}");
            assert_eq!(advice.server.as_deref(), Some(selected));
        }
    }

    #[test]
    fn action_codes_should_be_snake_case() {
        let actions = [
            Action::Init,
            Action::Sync,
            Action::Doctor,
            Action::InspectSync,
            Action::Resolve,
            Action::CheckName,
            Action::Approve,
            Action::AcceptRisk,
            Action::SetVariables,
            Action::NotOffered,
            Action::Select,
            Action::Adopt,
            Action::AddSource,
            Action::None,
        ];
        let codes: BTreeSet<&str> = actions.iter().map(|action| action.as_str()).collect();
        assert_eq!(codes.len(), actions.len());
        assert!(codes.iter().all(|code| {
            !code.starts_with('_')
                && !code.ends_with('_')
                && !code.contains("__")
                && code
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        }));
    }
}
