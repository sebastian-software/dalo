//! The sync report: its model, the entry notices and the text and JSON
//! rendering.
//!
//! Output rules: reports name only harness, scope, file path, entry name,
//! operation, outcome, gaps, hold reasons and positions, plus the plain
//! hashes of entries dalo mcp wrote itself and the keyed display hashes of
//! taken-over ones (see [`crate::mcp::hashkey`]). They never contain field
//! values, plain hashes of foreign entries, child process output, or
//! `toml_edit` or `serde_json` error text. The documented exceptions:
//!
//! - the Codex approval policy of an entry (`approval_policy_changes`, see
//!   [`super::policy`]): validated, non-secret modes and accepted tool
//!   names; under a neutral `tool_policy` also the accepted tool
//!   names of `disabled_tools` (`before`/`after.disabled_tools` and
//!   `deny_changes`);
//! - the Claude Code permission rules of an entry
//!   (`permission_rule_changes`, see [`super::rule_changes`]): only the
//!   owned forms `mcp__<server>__<tool>` of a policy tool, in a conflict
//!   also the server-wide forms `mcp__<server>` and `mcp__<server>__*`, the
//!   user settings path and a refusal code; every other element of a
//!   settings file appears only as a count, never as text;
//! - `widening`: the harness and the target id of a pair a `tool_policy`
//!   reaches for the first time without a hash change;
//! - the `note` gaps of a `tool_policy` (an excluded client, a dotted
//!   `deny` / `ask`): accepted tool names and the Claude Code rules they
//!   render.
//!
//! Both new per-entry fields are always present and `null` when they do
//! not apply.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::policy::{PolicyChanges, actual_pairs};
use super::rule_changes::{RuleChanges, Widening};
use super::{HeldReason, Operation};
use crate::mcp::adapter::{AdapterTexts, Gap, GapSeverity, Scope};
use crate::mcp::config::Harness;
use crate::mcp::error::{EXIT_ENVIRONMENT, EXIT_FAILURE, EXIT_UNSAFE, Error};
use crate::mcp::next::Recovery;
use crate::mcp::output::{display_field, escape_field};

/// The outcome of one entry in the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Applied,
    Planned,
    Failed,
    Recorded,
    Unchanged,
    Blocked,
    Kept,
    RolledBack,
    Lost,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Applied => "applied",
            Outcome::Planned => "planned",
            Outcome::Failed => "failed",
            Outcome::Recorded => "recorded",
            Outcome::Unchanged => "unchanged",
            Outcome::Blocked => "blocked",
            Outcome::Kept => "kept",
            Outcome::RolledBack => "rolled_back",
            Outcome::Lost => "lost",
        }
    }
}

/// The status of one harness location in the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HarnessStatus {
    /// Planned and, unless a dry run, applied.
    Synced,
    /// Neither the harness file nor its binary exists.
    NotPresent,
    /// The harness failed with an error.
    Failed,
    /// The recorded file differs; nothing was planned.
    LocationChanged,
    /// The entry root cannot be edited; nothing was planned.
    Unsupported,
}

impl HarnessStatus {
    fn as_str(self) -> &'static str {
        match self {
            HarnessStatus::Synced => "synced",
            HarnessStatus::NotPresent => "not_present",
            HarnessStatus::Failed => "failed",
            HarnessStatus::LocationChanged => "location_changed",
            HarnessStatus::Unsupported => "unsupported",
        }
    }
}

pub(super) struct EntryReport {
    pub(super) policy_ownership: Option<crate::mcp::adapter::codex::ownership::PolicyOwnership>,
    pub(super) local_policy: Option<crate::mcp::redact::LocalPolicyObservation>,
    pub(super) revocation_blocked: bool,
    pub(super) name: String,
    pub(super) operation: Operation,
    pub(super) outcome: Outcome,
    pub(super) gaps: Vec<Gap>,
    pub(super) reason: Option<HeldReason>,
    pub(super) notice: Option<String>,
    /// The plain owned hash, only for an entry dalo mcp wrote itself.
    pub(super) hash: Option<String>,
    /// The keyed display hash of an owned hash dalo mcp did not write (a
    /// take-over), when the store has a key.
    pub(super) display_hash: Option<String>,
    pub(super) error: Option<Error>,
    /// The approval-policy change of a Codex entry.
    pub(super) policy: Option<PolicyChanges>,
    /// The permission-rule changes of a Claude Code entry
    /// (`permission_rule_changes`).
    pub(super) rules: Option<RuleChanges>,
    /// The widening of the entry's `tool_policy` to this pair.
    pub(super) widening: Option<Widening>,
}

pub(super) struct HarnessReport {
    pub(super) harness: Harness,
    pub(super) scope: Scope,
    pub(super) file: Option<PathBuf>,
    pub(super) status: HarnessStatus,
    pub(super) created: bool,
    pub(super) error: Option<Error>,
    pub(super) notices: Vec<String>,
    pub(super) entries: Vec<EntryReport>,
}

impl HarnessReport {
    pub(super) fn new(harness: Harness, scope: Scope) -> Self {
        Self {
            harness,
            scope,
            file: None,
            status: HarnessStatus::Synced,
            created: false,
            error: None,
            notices: Vec::new(),
            entries: Vec::new(),
        }
    }

    pub(super) fn failed(mut self, error: Error) -> Self {
        self.status = HarnessStatus::Failed;
        self.error = Some(error);
        self
    }

    pub(super) fn blocked(&self) -> usize {
        let root = usize::from(self.status == HarnessStatus::Unsupported);
        root + self
            .entries
            .iter()
            .filter(|entry| entry.operation.blocks())
            .count()
    }

    pub(super) fn exit_code(&self) -> u8 {
        match &self.error {
            Some(error) => error.exit_code(),
            None if self.blocked() > 0 => EXIT_FAILURE,
            None => 0,
        }
    }

    fn json(&self) -> Value {
        json!({
            "harness": self.harness.as_str(),
            "scope": self.scope.as_str(),
            "file": self.file.as_ref().map(|file| file.to_string_lossy().into_owned()),
            "status": self.status.as_str(),
            "created": self.created,
            "error": self.error.as_ref().map(Error::to_json),
            "notices": self.notices,
            "entries": self.entries.iter().map(|entry| json!({
                "name": entry.name,
                "operation": entry.operation.as_str(),
                "outcome": entry.outcome.as_str(),
                "reason": entry.reason.map(HeldReason::as_str),
                "notice": entry.notice,
                "hash": entry.hash,
                "display_hash": entry.display_hash,
                "gaps": entry.gaps,
                "error": entry.error.as_ref().map(Error::to_json),
                "approval_policy_changes": entry.policy,
                "permission_rule_changes": entry.rules,
                "widening": entry.widening,
                "policy_ownership": entry.policy_ownership,
                "hash_domain": entry.policy_ownership.map(|ownership| ownership.hash_domain()),
                "local_policy": entry.local_policy,
                "revocation_blocked": entry.revocation_blocked,
            })).collect::<Vec<_>>(),
        })
    }

    fn text(&self, out: &mut String) {
        // Escaped as a field: a configuration directory with a line break
        // cannot forge a line such as `next:`.
        let file = self
            .file
            .as_ref()
            .map_or_else(|| "-".to_owned(), |file| display_field(file));
        out.push_str(&format!(
            "{} ({}): {file}: {}",
            self.harness.as_str(),
            self.scope.as_str(),
            self.status.as_str()
        ));
        if self.created {
            out.push_str(" (file created)");
        }
        if let Some(error) = &self.error {
            out.push_str(&format!(
                "\n  error: {} [{}]",
                error.message(),
                error.reason()
            ));
        }
        // Notices are escaped as fields: a path in one cannot forge a line,
        // and the commands in them are printable already (see
        // [`Recovery::hint`]), so escaping leaves them as they are.
        for notice in &self.notices {
            out.push_str(&format!("\n  notice: {}", escape_field(notice)));
        }
        for entry in &self.entries {
            out.push_str(&format!(
                "\n  {}\t{}\t{}",
                entry.operation.as_str(),
                entry.name,
                entry.outcome.as_str()
            ));
            if let Some(reason) = entry.reason {
                out.push_str(&format!(" ({})", reason.as_str()));
            }
            if let Some(notice) = &entry.notice {
                out.push_str(&format!("\n    {}", escape_field(notice)));
            }
            for line in entry.policy.iter().flat_map(PolicyChanges::text) {
                out.push_str(&format!("\n    {line}"));
            }
            for line in entry.rules.iter().flat_map(RuleChanges::text) {
                out.push_str(&format!("\n    {line}"));
            }
            if let Some(widening) = &entry.widening {
                out.push_str(&format!("\n    {}", widening.text()));
            }
            if let Some(error) = &entry.error {
                out.push_str(&format!(
                    "\n    error: {} [{}]",
                    error.message(),
                    error.reason()
                ));
            }
            for gap in &entry.gaps {
                let severity = match gap.severity {
                    GapSeverity::Note => "note",
                    GapSeverity::Important => "important",
                };
                out.push_str(&format!(
                    "\n    {severity} gap `{}`: {}",
                    gap.field, gap.reason
                ));
            }
        }
    }
}

/// What the notice of a drifted entry knows about its approval policy.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct DriftPolicy<'a> {
    /// The policy change `--take-over` would make.
    pub(super) changes: Option<&'a PolicyChanges>,
    /// Whether the actual entry differs from the current rendering only in
    /// its approval policy.
    pub(super) only: bool,
    /// Whether the actual entry carries an approval policy: any server
    /// default or tool `approval_mode`, valid or not
    /// ([`crate::mcp::adapter::codex::policy::carries_mode`]).
    pub(super) carried: bool,
}

/// The entry notice for an operation. `desired` tells whether the server is
/// still selected and resolved for the harness; `policy` describes the
/// approval policy of a drifted Codex entry.
#[allow(clippy::too_many_arguments)]
pub(super) fn notice(
    operation: Operation,
    name: &str,
    harness: Harness,
    texts: &AdapterTexts,
    taken_over: bool,
    desired: bool,
    policy: DriftPolicy<'_>,
    recovery: &Recovery,
) -> Option<String> {
    let harness = harness.as_str();
    // Scoped to the provider: a bare take-over would also take over the
    // same-name entries of the other providers.
    let take_over = || recovery.hint(&format!("sync --provider {harness} --take-over {name}"));
    let unmanage = || recovery.hint(&format!("unmanage {name} --provider {harness}"));
    let text = match operation {
        // A take-over of an entry that is no longer desired removes it;
        // `unmanage` keeps it as it is.
        Operation::Drift if !desired => format!(
            "changed outside dalo mcp and no longer selected; run {} to remove it; {} keeps it{}",
            take_over(),
            unmanage(),
            if policy.carried {
                ", including its approval policy"
            } else {
                ""
            }
        ),
        // Policy-only drift names the pairs a take-over discards; it does
        // not claim who changed them (state keeps hashes only).
        Operation::Drift if policy.only && policy.changes.is_some() => {
            let pairs = policy.changes.map(actual_pairs).unwrap_or_default();
            format!(
                "changed outside dalo mcp in its approval policy only ({}); {} discards these modes and writes the definition's policy",
                pairs.join(", "),
                take_over()
            )
        }
        Operation::Drift => format!(
            "changed outside Dalo MCP; run {} to accept the change",
            take_over()
        ),
        Operation::Collision => format!(
            "an entry with this name exists and is not managed by dalo-mcp; run {} to manage it",
            take_over()
        ),
        Operation::IdenticalCollision => format!(
            "an identical entry exists and is not managed by dalo-mcp; run {} to manage it without a write",
            take_over()
        ),
        Operation::Vanished => format!(
            "removed outside dalo mcp and re-added; run {} to keep it removed",
            unmanage()
        ),
        Operation::Held => "held; the managed entry is left unchanged".to_owned(),
        Operation::Orphaned => {
            "the managed entry is gone and no longer selected; the record is dropped".to_owned()
        }
        Operation::LocationChanged => format!(
            "recorded for another file (did `{}` change?); run {} to manage it at the new location",
            texts.location_variable,
            recovery.hint(&format!("sync --provider {harness} --relocate"))
        ),
        Operation::Unsupported => format!("{} or run {}", texts.unsupported_entry, unmanage()),
        Operation::Blocked => "an important gap blocks this entry; it is not written".to_owned(),
        Operation::Add | Operation::Update | Operation::Remove | Operation::Unchanged => {
            return taken_over.then(|| "taken over".to_owned());
        }
    };
    Some(if taken_over {
        format!("taken over; {text}")
    } else {
        text
    })
}

/// The priority of an exit code, in the order 3, 4, 1, 0.
pub(crate) fn rank(code: u8) -> u8 {
    match code {
        EXIT_UNSAFE => 4,
        EXIT_ENVIRONMENT => 3,
        EXIT_FAILURE => 2,
        _ => 1,
    }
}

/// The aggregate error of a sync: the highest-priority harness code, in the
/// order 3, 4, 1, 0.
pub(super) fn aggregate_error(reports: &[HarnessReport]) -> Option<Error> {
    let worst = reports
        .iter()
        .filter(|report| report.exit_code() != 0)
        .max_by_key(|report| rank(report.exit_code()));
    worst.map(|report| match &report.error {
        Some(error) => error.clone(),
        None => Error::SyncBlocked {
            count: reports.iter().map(HarnessReport::blocked).sum(),
        },
    })
}

/// Renders the harness reports as text and as the `sync` JSON document.
pub(super) fn render(reports: &[HarnessReport], store: &str, dry_run: bool) -> (Value, String) {
    let mut text = String::new();
    for (index, report) in reports.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        report.text(&mut text);
    }
    if reports.is_empty() {
        text.push_str("No harness to sync.");
    }
    if dry_run {
        text.push_str("\nDry run: nothing was written.");
    }
    let data = json!({
        "store": store,
        "dry_run": dry_run,
        "harnesses": reports.iter().map(HarnessReport::json).collect::<Vec<_>>(),
    });
    (data, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_of_an_unselected_entry_should_advise_removal_or_unmanage() {
        let texts = &crate::mcp::adapter::codex::TEXTS;
        let none = DriftPolicy::default();
        let selected = notice(
            Operation::Drift,
            "a",
            Harness::Codex,
            texts,
            false,
            true,
            none,
            &Recovery::default(),
        )
        .unwrap();
        assert!(selected.contains("--take-over a"), "{selected}");
        let unselected = notice(
            Operation::Drift,
            "a",
            Harness::Codex,
            texts,
            false,
            false,
            none,
            &Recovery::default(),
        )
        .unwrap();
        assert_eq!(
            unselected,
            "changed outside dalo mcp and no longer selected; run `dalo mcp sync --provider codex --take-over a` to remove it; `dalo mcp unmanage a --provider codex` keeps it"
        );
        let carried = DriftPolicy {
            carried: true,
            ..none
        };
        let unselected = notice(
            Operation::Drift,
            "a",
            Harness::Codex,
            texts,
            false,
            false,
            carried,
            &Recovery::default(),
        )
        .unwrap();
        assert!(
            unselected.ends_with("keeps it, including its approval policy"),
            "{unselected}"
        );
        assert_eq!(
            notice(
                Operation::Update,
                "a",
                Harness::Codex,
                texts,
                true,
                true,
                none,
                &Recovery::default(),
            )
            .as_deref(),
            Some("taken over")
        );
        assert_eq!(
            notice(
                Operation::Add,
                "a",
                Harness::Codex,
                texts,
                false,
                true,
                none,
                &Recovery::default(),
            ),
            None
        );
        let claude = &crate::mcp::adapter::claude::TEXTS;
        let moved = notice(
            Operation::LocationChanged,
            "a",
            Harness::Claude,
            claude,
            false,
            true,
            none,
            &Recovery::default(),
        )
        .unwrap();
        assert!(moved.contains("CLAUDE_CONFIG_DIR"), "{moved}");
        let odd = notice(
            Operation::Unsupported,
            "a",
            Harness::Claude,
            claude,
            false,
            true,
            none,
            &Recovery::default(),
        )
        .unwrap();
        assert!(odd.starts_with("not a JSON object"), "{odd}");
        // A report on a named target with a store flag suggests commands on
        // that target and that store, never on the default profile.
        let work = crate::mcp::target::Target {
            id: "work".to_owned(),
            harness: Harness::Codex,
            config_dir: Some(std::path::PathBuf::from("/w")),
        };
        let env = crate::mcp::store::Environment::default();
        let recovery = Recovery::new(Some(std::path::Path::new("/s")), &env, Some(&work));
        let targeted = notice(
            Operation::Drift,
            "a",
            Harness::Codex,
            texts,
            false,
            false,
            none,
            &recovery,
        )
        .unwrap();
        assert_eq!(
            targeted,
            "changed outside dalo mcp and no longer selected; run `dalo --store /s mcp sync --provider codex --take-over a --target work` to remove it; `dalo --store /s mcp unmanage a --provider codex --target work` keeps it"
        );
        let forged = Recovery::new(Some(std::path::Path::new("/s\nnext: forged")), &env, None);
        let unprintable = notice(
            Operation::Vanished,
            "a",
            Harness::Codex,
            texts,
            false,
            true,
            none,
            &forged,
        )
        .unwrap();
        assert!(!unprintable.contains('\n'), "{unprintable}");
        assert!(
            unprintable.contains(crate::term::UNPRINTABLE_COMMAND),
            "{unprintable}"
        );
        assert_eq!(Outcome::RolledBack.as_str(), "rolled_back");
        assert_eq!(Outcome::Lost.as_str(), "lost");
    }

    fn entry(rules: Option<RuleChanges>, widening: Option<Widening>) -> EntryReport {
        EntryReport {
            policy_ownership: None,
            local_policy: None,
            revocation_blocked: false,
            name: "gh".to_owned(),
            operation: Operation::Add,
            outcome: Outcome::Applied,
            gaps: Vec::new(),
            reason: None,
            notice: None,
            hash: None,
            display_hash: None,
            error: None,
            policy: None,
            rules,
            widening,
        }
    }

    #[test]
    fn rule_changes_and_widening_should_be_always_present_and_rendered() {
        use super::super::rule_changes::{RuleChange, RuleChangeKind, RuleOutcome};
        use crate::mcp::adapter::claude::RuleArray;
        let mut report = HarnessReport::new(Harness::Claude, Scope::User);
        report.entries.push(entry(None, None));
        let (data, text) = render(&[report], "/s", false);
        let json = &data["harnesses"][0]["entries"][0];
        assert_eq!(json["permission_rule_changes"], Value::Null);
        assert_eq!(json["widening"], Value::Null);
        assert_eq!(text, "claude (user): -: synced\n  add\tgh\tapplied");

        let rules = RuleChanges {
            settings: PathBuf::from("/h/.claude/settings.json"),
            rules: vec![RuleChange::new(
                RuleArray::Deny,
                "mcp__gh__delete".to_owned(),
                RuleChangeKind::Add,
                RuleOutcome::Planned,
            )],
            conflicts: Vec::new(),
            other_rules: 0,
            refused: None,
        };
        let widening = Widening {
            harness: Harness::Claude,
            target: "default-claude".to_owned(),
        };
        let mut report = HarnessReport::new(Harness::Claude, Scope::User);
        report.entries.push(entry(Some(rules), Some(widening)));
        let (data, text) = render(&[report], "/s", true);
        let json = &data["harnesses"][0]["entries"][0];
        assert_eq!(
            json["permission_rule_changes"]["rules"][0],
            json!({ "array": "deny", "rule": "mcp__gh__delete", "change": "add",
                    "phase": "tightening", "outcome": "planned" })
        );
        assert_eq!(
            json["widening"],
            json!({ "harness": "claude", "target": "default-claude" })
        );
        assert_eq!(
            text,
            "claude (user): -: synced\n  add\tgh\tapplied\
             \n    permission rule: add deny mcp__gh__delete (planned)\
             \n    widening: tool_policy reaches target default-claude (claude) for the first time, without a new approval\
             \nDry run: nothing was written."
        );
    }

    #[test]
    fn sync_report_should_summarize_statuses_and_the_aggregate_error() {
        assert_eq!(HarnessStatus::NotPresent.as_str(), "not_present");
        assert_eq!(HarnessStatus::LocationChanged.as_str(), "location_changed");
        let mut unsupported = HarnessReport::new(Harness::Codex, Scope::User);
        unsupported.status = HarnessStatus::Unsupported;
        assert_eq!(unsupported.blocked(), 1);
        assert_eq!(unsupported.exit_code(), EXIT_FAILURE);
        let failed = HarnessReport::new(Harness::Codex, Scope::User).failed(Error::HomeUnset);
        assert_eq!(failed.status, HarnessStatus::Failed);
        let error = aggregate_error(&[unsupported, failed]).unwrap();
        assert_eq!(error.reason(), "home_unset");
        assert!(aggregate_error(&[HarnessReport::new(Harness::Codex, Scope::User)]).is_none());
    }
}
