//! The permission-rule part of the sync report: per Claude Code entry, how the owned
//! `permissions.allow` / `ask` / `deny` rules of its server change
//! (`permission_rule_changes`), and per entry of either harness whether a
//! `tool_policy` reaches a (harness, target) pair for the first time without
//! a hash change (`widening`).
//!
//! Output rules: a rule is shown only in the forms dalo mcp derives for a
//! managed server, `mcp__<server>__<tool>` for a tool of its policy, plus
//! the server-wide forms `mcp__<server>` and `mcp__<server>__*` in a
//! conflict. Every other element of a settings file appears only as a count
//! ([`RuleChanges::other_rules`]). A refusal is shown by its stable code.
//!
//! The JSON shape (see `docs/reference.md`, "MCP adapters, named targets, and sync flags"):
//!
//! ```json
//! { "settings": "/home/me/.claude/settings.json",
//!   "rules": [ { "array": "deny", "rule": "mcp__github__delete_repo",
//!                "change": "add", "phase": "tightening", "outcome": "applied" } ],
//!   "conflicts": [ { "kind": "contradicting", "source": "user_settings",
//!                    "array": "allow", "rule": "mcp__github__delete_repo" } ],
//!   "other_rules": 0,
//!   "refused": null }
//! ```
//!
//! A Claude Code entry gets `permission_rule_changes` from the rule sync
//! (`rule_sync`); an entry of either harness gets `widening` from the
//! executor, which compares the (harness, target) pair with the records of
//! every target at the start of the run.

use std::path::PathBuf;

use serde::{Serialize, Serializer};

use crate::mcp::adapter::claude::RuleArray;
use crate::mcp::config::Harness;
use crate::mcp::next::Recovery;

/// What dalo mcp does, or would do, with one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RuleChangeKind {
    /// A rule of the definition that dalo mcp writes and then owns.
    Add,
    /// An owned rule that is missing from its array, written again: a lost
    /// `deny` / `ask` always (fail closed), a lost `allow` only under
    /// `sync --provider claude --take-over <server>`.
    ReAdd,
    /// An owned rule that dalo mcp removes.
    Remove,
    /// An owned rule that is present and still wanted.
    Keep,
    /// An identical manual rule adopted as owned without a write
    /// (`--take-over`).
    TakeOver,
}

/// The write phase of a change, in the order sync writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RulePhase {
    /// Before the entry step: an added `deny` / `ask`, a removed `allow`.
    Tightening,
    /// After the entry step verifies: a removed `deny` / `ask`, an added
    /// `allow`.
    Loosening,
}

/// The write phase of a change to a rule of `array`: an added or re-added
/// `deny` / `ask` and a removed `allow` tighten, a removed `deny` / `ask`
/// and an added or re-added `allow` loosen; `keep` and `take_over` write
/// nothing.
pub(super) fn phase(array: RuleArray, change: RuleChangeKind) -> Option<RulePhase> {
    let allow = array == RuleArray::Allow;
    match change {
        RuleChangeKind::Add | RuleChangeKind::ReAdd if allow => Some(RulePhase::Loosening),
        RuleChangeKind::Add | RuleChangeKind::ReAdd => Some(RulePhase::Tightening),
        RuleChangeKind::Remove if allow => Some(RulePhase::Tightening),
        RuleChangeKind::Remove => Some(RulePhase::Loosening),
        RuleChangeKind::Keep | RuleChangeKind::TakeOver => None,
    }
}

/// What happened to one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RuleOutcome {
    /// A dry run would write it (or record a take-over).
    Planned,
    /// Written and settled as owned (or, for a removal, released).
    Applied,
    /// The settings write failed; the entry carries the error.
    Failed,
    /// Not written: the settings file was refused
    /// (`claude-settings-refused`).
    Blocked,
    /// A loosening change not made because the entry step of this run did
    /// not verify; the next sync retries it.
    Skipped,
    /// A kept rule; nothing to do.
    Unchanged,
    /// A take-over: only the write state changed.
    Recorded,
    /// A lost owned `allow`: per-rule drift, not restored without
    /// `sync --provider claude --take-over <server>`.
    Drift,
    /// An identical manual rule exists; it stays unowned until
    /// `sync --provider claude --take-over <server>`.
    Collision,
    /// Not written: the entry is frozen (`drift`, `held`, `unsupported`,
    /// `location_changed` without `--relocate`).
    Frozen,
    /// Not written: the entry waits for `--take-over` (`collision`,
    /// `identical_collision`) or for the cause of a `blocked` to be fixed.
    Waiting,
}

/// One rule of an entry's server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RuleChange {
    /// The array the rule belongs to.
    #[serde(serialize_with = "array_key")]
    pub(super) array: RuleArray,
    /// The rule, `mcp__<server>__<tool>`.
    pub(super) rule: String,
    /// What dalo mcp does, or would do.
    pub(super) change: RuleChangeKind,
    /// The write phase of an add, re-add or remove; `None` otherwise.
    pub(super) phase: Option<RulePhase>,
    /// What happened.
    pub(super) outcome: RuleOutcome,
}

impl RuleChange {
    /// A change with its write phase derived from the array and the change.
    pub(super) fn new(
        array: RuleArray,
        rule: String,
        change: RuleChangeKind,
        outcome: RuleOutcome,
    ) -> Self {
        Self {
            array,
            rule,
            change,
            phase: phase(array, change),
            outcome,
        }
    }

    /// Whether this is a tightening change that is applied or planned: the
    /// restart notice ([`RESTART_NOTICE`]) follows from it.
    pub(super) fn tightens(&self) -> bool {
        self.phase == Some(RulePhase::Tightening)
            && matches!(self.outcome, RuleOutcome::Applied | RuleOutcome::Planned)
    }

    /// The text line: `permission rule: <change> <array> <rule> (<outcome>)`.
    fn text(&self) -> String {
        format!(
            "permission rule: {} {} {} ({})",
            as_str(&self.change),
            self.array.key(),
            self.rule,
            as_str(&self.outcome)
        )
    }
}

/// The kind of a conflicting manual rule. Conflicts never block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ConflictKind {
    /// The identifier of a policy rule in another array.
    Contradicting,
    /// The identifier of a policy rule in the same array of the project
    /// settings (in the user settings, it is a rule-level collision).
    SameRule,
    /// A server-wide rule, `mcp__<server>` or `mcp__<server>__*`.
    ServerWide,
}

/// The settings file a conflicting rule was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RuleSource {
    /// The target's user `settings.json`.
    UserSettings,
    /// The working directory's trusted project `.claude/settings.json`.
    ProjectSettings,
}

/// One conflicting manual rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RuleConflict {
    /// Why it conflicts.
    pub(super) kind: ConflictKind,
    /// Where it was read.
    pub(super) source: RuleSource,
    /// The array it is in.
    #[serde(serialize_with = "array_key")]
    pub(super) array: RuleArray,
    /// The rule: `mcp__<server>__<tool>` for a tool of the policy,
    /// `mcp__<server>` or `mcp__<server>__*`.
    pub(super) rule: String,
}

impl RuleConflict {
    /// The text line:
    /// `permission rule conflict (<kind>, <source>): <array> <rule>`.
    pub(super) fn text(&self) -> String {
        format!(
            "permission rule conflict ({}, {}): {} {}",
            as_str(&self.kind),
            as_str(&self.source),
            self.array.key(),
            self.rule
        )
    }
}

/// The permission-rule changes of one Claude Code entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RuleChanges {
    /// The user settings path the rules are written to or recorded for, as
    /// resolved before following a symlink (the record key).
    #[serde(serialize_with = "lossy_path")]
    pub(super) settings: PathBuf,
    /// Every rule of the rendering and every rule record of the server,
    /// sorted by array (`allow`, `ask`, `deny`) and rule.
    pub(super) rules: Vec<RuleChange>,
    /// The conflicting manual rules, sorted by source (user settings first),
    /// array and rule.
    pub(super) conflicts: Vec<RuleConflict>,
    /// The number of further manual rules for the server in the inspected
    /// settings files that are not shown.
    pub(super) other_rules: usize,
    /// The refusal code of the settings file, or `None`.
    pub(super) refused: Option<&'static str>,
}

impl RuleChanges {
    /// Whether a tightening change is applied or planned.
    pub(super) fn tightens(&self) -> bool {
        self.rules.iter().any(RuleChange::tightens)
    }

    /// The text lines below the entry line: every rule except a kept one,
    /// the refusal, the conflicts and the count of rules not shown.
    pub(super) fn text(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .rules
            .iter()
            .filter(|rule| rule.change != RuleChangeKind::Keep)
            .map(RuleChange::text)
            .collect();
        if let Some(code) = self.refused {
            lines.push(format!(
                "permission rules: {} refused ({code})",
                self.settings.to_string_lossy()
            ));
        }
        lines.extend(self.conflicts.iter().map(RuleConflict::text));
        if self.other_rules > 0 {
            lines.push(format!(
                "permission rules: {} other rule(s) for this server not shown",
                self.other_rules
            ));
        }
        lines
    }
}

/// A `tool_policy` that reaches a (harness, target) pair for the first time
/// while `definition_hash` is unchanged since the last applied hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Widening {
    /// The harness of the pair.
    pub(super) harness: Harness,
    /// The target id of the pair.
    pub(super) target: String,
}

impl Widening {
    /// The text line.
    pub(super) fn text(&self) -> String {
        format!(
            "widening: tool_policy reaches target {} ({}) for the first time, without a new approval",
            self.target,
            self.harness.as_str()
        )
    }
}

/// The harness notice of a Claude Code report with a tightening change
/// applied or planned ([`RuleChanges::tightens`]); added once per report.
pub(super) const RESTART_NOTICE: &str = "restart running Claude Code sessions: a running session may not enforce tightened permission rules and can drop them when it rewrites settings.json";

/// The harness notice of a Claude Code report with a rule change applied or
/// planned: the settings dalo mcp does not inspect for conflicts.
pub(super) const LIMITATION_NOTICE: &str = "managed and enterprise settings and the project settings of other repositories are not inspected; they can add or override permission rules";

/// The entry notice part for a removal of a Claude Code rule that leaves its
/// tool without an owned rule.
pub(crate) const CLAUDE_INHERITED: &str =
    "removed permission rules fall back to Claude Code's own prompting";

/// The entry notice part for a Codex tool that loses its `tool_policy`
/// rule (an `update` under a neutral policy).
pub(super) const CODEX_INHERITED: &str =
    "removed approval rules fall back to the server default mode or the tool annotations";

/// The entry notice part of a Codex `update` that writes a neutral `deny`
/// again after it was removed from `disabled_tools` by hand.
pub(super) const DENY_RESTORED: &str = "a denied tool was removed from `disabled_tools` outside dalo mcp and is denied again; change `tool_policy` to allow it";

/// The entry notice part for a re-added lost owned `deny` / `ask`.
pub(super) fn re_add_hint(server: &str, recovery: &Recovery) -> String {
    format!(
        "a managed `deny` or `ask` rule was removed outside dalo mcp and re-added; run {} to stop managing its rules",
        recovery.hint(&format!("unmanage {server} --provider claude"))
    )
}

/// The entry notice part for a lost owned `allow` (per-rule drift).
pub(super) fn drift_hint(server: &str, recovery: &Recovery) -> String {
    format!(
        "a managed `allow` rule was removed outside dalo-mcp; run {} to restore it",
        recovery.hint(&format!("sync --provider claude --take-over {server}"))
    )
}

/// The entry notice part for a rule-level collision.
pub(super) fn collision_hint(server: &str, recovery: &Recovery) -> String {
    format!(
        "an identical permission rule exists and is not managed by dalo-mcp; run {} to manage it",
        recovery.hint(&format!("sync --provider claude --take-over {server}"))
    )
}

/// The serialized string of a unit enum variant.
fn as_str<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(text)) => text,
        _ => String::new(),
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's serialize_with passes a reference"
)]
fn array_key<S: Serializer>(array: &RuleArray, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(array.key())
}

fn lossy_path<S: Serializer>(path: &std::path::Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> RuleChanges {
        RuleChanges {
            settings: PathBuf::from("/home/me/.claude/settings.json"),
            rules: vec![
                RuleChange::new(
                    RuleArray::Allow,
                    "mcp__gh__read".to_owned(),
                    RuleChangeKind::Add,
                    RuleOutcome::Skipped,
                ),
                RuleChange::new(
                    RuleArray::Ask,
                    "mcp__gh__write".to_owned(),
                    RuleChangeKind::Keep,
                    RuleOutcome::Unchanged,
                ),
                RuleChange::new(
                    RuleArray::Deny,
                    "mcp__gh__delete".to_owned(),
                    RuleChangeKind::ReAdd,
                    RuleOutcome::Applied,
                ),
            ],
            conflicts: vec![RuleConflict {
                kind: ConflictKind::ServerWide,
                source: RuleSource::ProjectSettings,
                array: RuleArray::Allow,
                rule: "mcp__gh__*".to_owned(),
            }],
            other_rules: 2,
            refused: None,
        }
    }

    #[test]
    fn the_phase_should_follow_the_array_and_the_change() {
        let phase = |array, change| {
            RuleChange::new(array, String::new(), change, RuleOutcome::Planned).phase
        };
        use RuleArray::{Allow, Ask, Deny};
        use RuleChangeKind::{Add, Keep, ReAdd, Remove, TakeOver};
        assert_eq!(phase(Deny, Add), Some(RulePhase::Tightening));
        assert_eq!(phase(Ask, ReAdd), Some(RulePhase::Tightening));
        assert_eq!(phase(Allow, Remove), Some(RulePhase::Tightening));
        assert_eq!(phase(Allow, Add), Some(RulePhase::Loosening));
        assert_eq!(phase(Allow, ReAdd), Some(RulePhase::Loosening));
        assert_eq!(phase(Deny, Remove), Some(RulePhase::Loosening));
        assert_eq!(phase(Ask, Keep), None);
        assert_eq!(phase(Allow, TakeOver), None);
    }

    #[test]
    fn only_applied_or_planned_tightening_should_require_a_restart() {
        let changes = sample();
        assert!(changes.tightens());
        let mut quiet = sample();
        quiet.rules.retain(|rule| rule.array != RuleArray::Deny);
        assert!(!quiet.tightens());
        let frozen = RuleChange::new(
            RuleArray::Deny,
            "mcp__gh__x".to_owned(),
            RuleChangeKind::Add,
            RuleOutcome::Frozen,
        );
        assert!(!frozen.tightens());
        assert!(!RESTART_NOTICE.is_empty() && !LIMITATION_NOTICE.is_empty());
    }

    #[test]
    fn the_json_shape_should_match_the_contract() {
        let value = serde_json::to_value(sample()).unwrap();
        assert_eq!(
            value,
            json!({
                "settings": "/home/me/.claude/settings.json",
                "rules": [
                    { "array": "allow", "rule": "mcp__gh__read", "change": "add",
                      "phase": "loosening", "outcome": "skipped" },
                    { "array": "ask", "rule": "mcp__gh__write", "change": "keep",
                      "phase": null, "outcome": "unchanged" },
                    { "array": "deny", "rule": "mcp__gh__delete", "change": "re_add",
                      "phase": "tightening", "outcome": "applied" }
                ],
                "conflicts": [
                    { "kind": "server_wide", "source": "project_settings",
                      "array": "allow", "rule": "mcp__gh__*" }
                ],
                "other_rules": 2,
                "refused": null
            })
        );
        let widening = Widening {
            harness: Harness::Claude,
            target: "default-claude".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&widening).unwrap(),
            json!({ "harness": "claude", "target": "default-claude" })
        );
        for (kind, text) in [
            (RuleChangeKind::TakeOver, "take_over"),
            (RuleChangeKind::Remove, "remove"),
        ] {
            assert_eq!(as_str(&kind), text);
        }
        for (outcome, text) in [
            (RuleOutcome::Failed, "failed"),
            (RuleOutcome::Blocked, "blocked"),
            (RuleOutcome::Recorded, "recorded"),
            (RuleOutcome::Drift, "drift"),
            (RuleOutcome::Collision, "collision"),
            (RuleOutcome::Waiting, "waiting"),
        ] {
            assert_eq!(as_str(&outcome), text);
        }
        assert_eq!(as_str(&ConflictKind::Contradicting), "contradicting");
        assert_eq!(as_str(&ConflictKind::SameRule), "same_rule");
        assert_eq!(as_str(&RuleSource::UserSettings), "user_settings");
    }

    #[test]
    fn text_lines_should_skip_kept_rules_and_name_conflicts_and_counts() {
        assert_eq!(
            sample().text(),
            [
                "permission rule: add allow mcp__gh__read (skipped)",
                "permission rule: re_add deny mcp__gh__delete (applied)",
                "permission rule conflict (server_wide, project_settings): allow mcp__gh__*",
                "permission rules: 2 other rule(s) for this server not shown",
            ]
        );
        let refused = RuleChanges {
            rules: vec![RuleChange::new(
                RuleArray::Deny,
                "mcp__gh__delete".to_owned(),
                RuleChangeKind::Add,
                RuleOutcome::Blocked,
            )],
            conflicts: Vec::new(),
            other_rules: 0,
            refused: Some("invalid_json"),
            ..sample()
        };
        assert_eq!(
            refused.text(),
            [
                "permission rule: add deny mcp__gh__delete (blocked)",
                "permission rules: /home/me/.claude/settings.json refused (invalid_json)",
            ]
        );
        let widening = Widening {
            harness: Harness::Codex,
            target: "work".to_owned(),
        };
        assert_eq!(
            widening.text(),
            "widening: tool_policy reaches target work (codex) for the first time, without a new approval"
        );
    }

    #[test]
    fn hints_should_name_the_server_and_the_command() {
        let bare = Recovery::default();
        assert!(re_add_hint("gh", &bare).contains("`dalo mcp unmanage gh --provider claude`"));
        assert!(
            drift_hint("gh", &bare).contains("`dalo mcp sync --provider claude --take-over gh`")
        );
        assert!(
            collision_hint("gh", &bare)
                .contains("`dalo mcp sync --provider claude --take-over gh`")
        );
        // On a named target, every hint names it and the store flag.
        let work = crate::mcp::target::Target {
            id: "work".to_owned(),
            harness: crate::mcp::config::Harness::Claude,
            config_dir: Some(std::path::PathBuf::from("/w")),
        };
        let env = crate::mcp::store::Environment::default();
        let targeted = Recovery::new(Some(std::path::Path::new("/s")), &env, Some(&work));
        assert!(
            re_add_hint("gh", &targeted)
                .contains("`dalo --store /s mcp unmanage gh --provider claude --target work`")
        );
        assert!(
            drift_hint("gh", &targeted).contains(
                "`dalo --store /s mcp sync --provider claude --take-over gh --target work`"
            )
        );
        assert!(CLAUDE_INHERITED.contains("own prompting"));
        assert!(CODEX_INHERITED.contains("server default mode"));
    }
}
