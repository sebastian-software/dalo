//! The pure permission-rule planner of a Claude Code sync: Claude Code rules
//! follow the state of the matching Claude Code entry. No I/O:
//! the executor (`rule_sync`) reads the settings file, settles pending
//! records, runs the writes in the write order and fills in the outcomes.
//!
//! For one server, [`plan_rules`] compares the rules its `tool_policy`
//! renders for Claude Code (`desired`), the rules dalo mcp owns (`owned`, the
//! settled records at the target's settings path) and the occurrences of
//! each rule in the settings file (`count`). The entry operation decides
//! the [`RuleMode`]:
//!
//! | Mode | Entry operations | Rules |
//! | --- | --- | --- |
//! | [`RuleMode::Write`] | add, update, unchanged, vanished, remove, orphaned | written or kept; an owned rule no longer wanted is removed |
//! | [`RuleMode::Waiting`] | collision, identical_collision, blocked | owned rules kept, an owned `allow` no longer wanted removed, a lost `deny` / `ask` re-added, everything else `waiting` |
//! | [`RuleMode::Frozen`] | drift, held, unsupported, location-changed | owned rules kept, an owned `allow` no longer wanted removed, a lost `deny` / `ask` re-added, everything else `frozen` |
//!
//! The managed-rule table: a lost owned `deny` / `ask` (removed, or moved
//! to another array) is re-added in every mode (fail closed); an owned
//! `allow` the policy no longer wants (its server revoked, deselected,
//! removed, or the tool dropped from the policy) is removed in every mode,
//! also while the entry itself is frozen or waiting (fail closed: a
//! hand-edited entry is preserved, but dalo mcp never keeps granting a tool
//! it no longer approves; a held server's rules count as wanted); a lost owned
//! `allow` is per-rule drift, re-added only under `--take-over <server>`; a
//! hand-made duplicate is present, so no drift; an identical manual rule is
//! a rule-level collision, left unowned and adopted without a write only
//! under `--take-over <server>`.

use std::collections::{BTreeMap, BTreeSet};

use super::Operation;
use super::rule_changes::{
    CLAUDE_INHERITED, RuleChange, RuleChangeKind, RuleOutcome, RulePhase, collision_hint,
    drift_hint, phase, re_add_hint,
};
use crate::mcp::adapter::claude::RuleArray;

/// How the rules of a server follow its entry's operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleMode {
    /// The rules are written or kept.
    Write,
    /// Frozen: only a lost owned `deny` / `ask` is re-added and an owned
    /// `allow` no longer wanted is removed.
    Frozen,
    /// Waiting for `--take-over` or for the cause of a block to be fixed:
    /// only a lost owned `deny` / `ask` is re-added and an owned `allow` no
    /// longer wanted is removed.
    Waiting,
}

impl RuleMode {
    /// The mode that follows an entry operation.
    pub(super) fn of(operation: Operation) -> Self {
        match operation {
            Operation::Add
            | Operation::Update
            | Operation::Unchanged
            | Operation::Vanished
            | Operation::Remove
            | Operation::Orphaned => RuleMode::Write,
            Operation::Collision | Operation::IdenticalCollision | Operation::Blocked => {
                RuleMode::Waiting
            }
            Operation::Drift
            | Operation::Held
            | Operation::Unsupported
            | Operation::LocationChanged => RuleMode::Frozen,
        }
    }

    /// The outcome of a change this mode holds back.
    fn held_back(self) -> Option<RuleOutcome> {
        match self {
            RuleMode::Write => None,
            RuleMode::Frozen => Some(RuleOutcome::Frozen),
            RuleMode::Waiting => Some(RuleOutcome::Waiting),
        }
    }
}

/// What the executor does with a planned rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleAction {
    /// Nothing; the outcome is final.
    None,
    /// Append the rule to its array.
    Add,
    /// Remove the owned occurrence (the last decoded-equal element).
    Remove,
    /// Record an identical manual rule as owned, without a write.
    TakeOver,
}

/// One rule of a server's plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlannedRule {
    /// The array.
    pub(super) array: RuleArray,
    /// The rule, `mcp__<server>__<tool>`.
    pub(super) rule: String,
    /// The reported change.
    pub(super) change: RuleChangeKind,
    /// What the executor does.
    pub(super) action: RuleAction,
    /// The outcome: final for [`RuleAction::None`], otherwise
    /// [`RuleOutcome::Planned`] until the executor runs the action.
    pub(super) outcome: RuleOutcome,
}

impl PlannedRule {
    fn new(
        array: RuleArray,
        rule: &str,
        change: RuleChangeKind,
        action: RuleAction,
        outcome: RuleOutcome,
    ) -> Self {
        Self {
            array,
            rule: rule.to_owned(),
            change,
            action,
            outcome,
        }
    }

    /// Whether the action runs in the tightening half, before the entry
    /// step: an added or re-added `deny` / `ask`, a removed `allow`, and the
    /// take-over of an identical `deny` / `ask`.
    pub(super) fn tightening(&self) -> bool {
        match self.action {
            RuleAction::None => false,
            RuleAction::TakeOver => self.array != RuleArray::Allow,
            RuleAction::Add | RuleAction::Remove => {
                phase(self.array, self.change) == Some(RulePhase::Tightening)
            }
        }
    }

    /// Whether the action runs in the loosening half, after the entry step
    /// verifies.
    pub(super) fn loosening(&self) -> bool {
        self.action != RuleAction::None && !self.tightening()
    }

    /// The report item.
    pub(super) fn report(&self) -> RuleChange {
        RuleChange::new(self.array, self.rule.clone(), self.change, self.outcome)
    }
}

/// The input of [`plan_rules`] for one server.
pub(super) struct RuleInput<'a> {
    /// The rules the server's `tool_policy` renders for Claude Code, by rule
    /// (empty when the server is not desired or has no policy that reaches
    /// Claude Code); `None` when unknown (a held server), so every owned
    /// rule counts as wanted.
    pub(super) desired: Option<&'a BTreeMap<String, RuleArray>>,
    /// The owned rules at the target's settings path.
    pub(super) owned: &'a BTreeSet<(RuleArray, String)>,
    /// The decoded-equal occurrences of a rule in its array.
    pub(super) count: &'a dyn Fn(RuleArray, &str) -> usize,
    /// The mode the entry operation decides.
    pub(super) mode: RuleMode,
    /// Whether `--take-over <server>` was given.
    pub(super) take_over: bool,
}

/// Plans the rules of one server, sorted by array and rule.
pub(super) fn plan_rules(input: &RuleInput<'_>) -> Vec<PlannedRule> {
    let wanted: BTreeSet<(RuleArray, String)> = match input.desired {
        Some(desired) => desired
            .iter()
            .map(|(rule, array)| (*array, rule.clone()))
            .collect(),
        None => input.owned.clone(),
    };
    let held = input.mode.held_back();
    let planned = RuleOutcome::Planned;
    input
        .owned
        .union(&wanted)
        .map(|(array, rule)| {
            let array = *array;
            let owned = input.owned.contains(&(array, rule.clone()));
            let is_wanted = wanted.contains(&(array, rule.clone()));
            let present = (input.count)(array, rule) > 0;
            let fixed =
                |change, outcome| PlannedRule::new(array, rule, change, RuleAction::None, outcome);
            let act = |change, action| PlannedRule::new(array, rule, change, action, planned);
            use RuleChangeKind::{Add, Keep, ReAdd, Remove, TakeOver};
            match (owned, is_wanted, present, held) {
                // An owned rule that is present and still wanted.
                (true, true, true, _) => fixed(Keep, RuleOutcome::Unchanged),
                // Removed from the policy (or its server is gone).
                (true, false, _, None) => act(Remove, RuleAction::Remove),
                // An owned `allow` no longer wanted is removed in every mode
                // (fail closed), even while the entry is frozen or waiting.
                (true, false, _, Some(_)) if array == RuleArray::Allow => {
                    act(Remove, RuleAction::Remove)
                }
                (true, false, true, Some(outcome)) => fixed(Remove, outcome),
                // A lost owned `deny` / `ask` is always re-added.
                (true, _, false, _) if array != RuleArray::Allow => act(ReAdd, RuleAction::Add),
                // A lost owned `allow`: per-rule drift.
                (true, _, false, None) if input.take_over => act(ReAdd, RuleAction::Add),
                (true, _, false, None) => fixed(ReAdd, RuleOutcome::Drift),
                (true, _, false, Some(outcome)) => fixed(ReAdd, outcome),
                // An identical manual rule: a rule-level collision.
                (false, _, true, None) if input.take_over => act(TakeOver, RuleAction::TakeOver),
                (false, _, true, None) => fixed(Add, RuleOutcome::Collision),
                (false, _, false, None) => act(Add, RuleAction::Add),
                (false, _, _, Some(outcome)) => fixed(Add, outcome),
            }
        })
        .collect()
}

/// Turns the plan of a server whose update ended `lost` (the entry is gone)
/// into: every owned `allow` removed (a tightening write after the entry
/// step), every added or taken-over `allow` skipped; `deny` / `ask` stay.
pub(super) fn lose_entry(rules: &mut [PlannedRule]) {
    for rule in rules
        .iter_mut()
        .filter(|rule| rule.array == RuleArray::Allow)
    {
        match (rule.change, rule.action) {
            (RuleChangeKind::Keep, _) => {
                rule.change = RuleChangeKind::Remove;
                rule.action = RuleAction::Remove;
                rule.outcome = RuleOutcome::Planned;
            }
            (_, RuleAction::Add | RuleAction::TakeOver) => {
                rule.action = RuleAction::None;
                rule.outcome = RuleOutcome::Skipped;
            }
            _ => {}
        }
    }
}

/// The parts the rules add to an entry notice, in the documented order:
/// a re-added `deny` / `ask`, a lost `allow`, a rule-level collision, and
/// the inherited behavior when a tool loses its last owned rule.
pub(super) fn notice_parts(
    server: &str,
    rules: &[PlannedRule],
    recovery: &crate::mcp::next::Recovery,
) -> Vec<String> {
    let done =
        |rule: &PlannedRule| matches!(rule.outcome, RuleOutcome::Applied | RuleOutcome::Planned);
    let mut parts = Vec::new();
    if rules.iter().any(|rule| {
        rule.change == RuleChangeKind::ReAdd && rule.array != RuleArray::Allow && done(rule)
    }) {
        parts.push(re_add_hint(server, recovery));
    }
    if rules.iter().any(|rule| rule.outcome == RuleOutcome::Drift) {
        parts.push(drift_hint(server, recovery));
    }
    if rules
        .iter()
        .any(|rule| rule.outcome == RuleOutcome::Collision)
    {
        parts.push(collision_hint(server, recovery));
    }
    let inherited = rules.iter().any(|removed| {
        removed.change == RuleChangeKind::Remove
            && done(removed)
            && !rules
                .iter()
                .any(|other| other.rule == removed.rule && other.change != RuleChangeKind::Remove)
    });
    if inherited {
        parts.push(CLAUDE_INHERITED.to_owned());
    }
    parts
}

#[cfg(test)]
mod tests;
