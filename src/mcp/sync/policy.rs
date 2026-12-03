//! The approval-policy part of the sync report: per Codex entry, how its
//! tool approval policy changes (`approval_policy_changes`), and whether a
//! drift is a policy-only drift (Decision 6 of the approval-policy plan).
//!
//! The one documented exception to "sync output never contains field
//! values": the non-secret approval modes and the accepted tool names, read
//! through the shared validator ([`crate::mcp::redact::native_policy_view`]), so
//! an invalid mode, an unknown nested key or an unsafe tool name is never
//! shown.
//!
//! The baseline is the policy the validator reads from the actual native
//! entry, compared with the policy of the new rendering:
//!
//! - `add` (also a vanished re-add): empty to the rendering;
//! - `update`: actual to the rendering, a return to inheritance included;
//! - `remove`: actual to empty;
//! - `drift`: actual to what `--take-over` would write, marked as that
//!   preview: the current rendering for a desired server, empty (a removal)
//!   for a server that is no longer desired.
//!
//! Every other operation, a non-Codex entry, and an entry whose policy does
//! not change have none (`null`).
//!
//! The policy keys are those of the definition's [`PolicyScope`]: under a
//! native or no policy `default_tools_approval_mode` and `tools`; under a
//! neutral `tool_policy` (d-mcp ADR 0009) also `disabled_tools`, which carries its
//! `deny` rules. There, a changed `disabled_tools` is a deny change
//! ([`crate::mcp::redact::DenyChange`]) and an entry that differs only in the
//! three keys is a policy-only drift. Without `tool_policy`, every result
//! stays as it was; the `*_in` variants take the scope explicitly, and sync
//! passes the scope of the current definition. The JSON shape of a deny
//! change (`deny_changes`, left out when empty) is the one d-mcp ADR 0009 decided
//! (open question 6).
//!
//! A drift whose only difference from the rendering is a missing
//! `disabled_tools` element of a neutral `deny` is no drift: the planner
//! re-renders it as an `update` ([`removed_denies`]), whose change shows the
//! element as `absent -> listed`.
//!
//! The scope comes from the current definition, because the records keep no
//! trace of the scope an entry was written under. So when `tool_policy` is
//! dropped from a definition, or its server is no longer desired, the
//! `update` or `remove` is reported in the native scope: its `tools` modes
//! still show as changes, but the `disabled_tools` elements that leave with
//! the policy are not listed in `deny_changes` (a native `disabled_tools`
//! override is never a deny change, so the output of a definition without
//! `tool_policy` stays unchanged). The entry write removes them all the
//! same.

use serde::Serialize;
use serde_json::Value;

use super::Operation;
use crate::mcp::adapter::codex::policy::{DISABLED_TOOLS_KEY, PolicyScope};
use crate::mcp::adapter::{ActualEntry, Adapter, RawEntry, Rendered, rendered_value};
use crate::mcp::redact::{
    ApprovalPolicyView, DenyChange, PolicyChange, deny_diff, native_policy_view_in, policy_diff,
};

/// The policy change of one entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PolicyChanges {
    /// `add`, `update`, `remove` or `drift`.
    pub(super) kind: &'static str,
    /// Whether `after` is what `sync --take-over` would write, not what
    /// this run writes (a `drift`).
    pub(super) take_over_preview: bool,
    /// The policy of the actual entry; empty for an `add`.
    pub(super) before: ApprovalPolicyView,
    /// The policy of the rendering; empty for a `remove`.
    pub(super) after: ApprovalPolicyView,
    /// The modes that differ, server default first.
    pub(super) changes: Vec<PolicyChange>,
    /// Under a neutral policy only: the `disabled_tools` changes, sorted by
    /// tool; always empty, and left out of the JSON, otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) deny_changes: Vec<DenyChange>,
}

impl PolicyChanges {
    /// Whether a shown policy contains `approve`.
    pub(super) fn grants_approve(&self) -> bool {
        self.before.grants_approve() || self.after.grants_approve()
    }

    /// Whether a tool that had a mode or a `disabled_tools` element before
    /// has neither after an `update`: it falls back to the server default
    /// mode or the tool annotations.
    pub(super) fn loses_a_rule(&self) -> bool {
        let named = |view: &ApprovalPolicyView| -> std::collections::BTreeSet<String> {
            view.tools
                .iter()
                .map(|tool| tool.tool.clone())
                .chain(view.disabled_tools.iter().cloned())
                .collect()
        };
        self.kind == "update" && !named(&self.before).is_subset(&named(&self.after))
    }

    /// The text lines below the entry line.
    pub(super) fn text(&self) -> Vec<String> {
        let label = if self.take_over_preview {
            format!(
                "{}, what `dalo mcp sync --take-over` would write",
                self.kind
            )
        } else {
            self.kind.to_owned()
        };
        let mut lines: Vec<String> = self
            .changes
            .iter()
            .map(|change| format!("approval policy ({label}): {}", change.text()))
            .chain(
                self.deny_changes
                    .iter()
                    .map(|change| format!("approval policy ({label}): {}", change.text())),
            )
            .collect();
        if !self.before.hidden.is_empty() {
            lines.push(format!(
                "approval policy ({label}): not shown: {}",
                self.before.hidden.join(", ")
            ));
        }
        if self.grants_approve() {
            lines.push(crate::mcp::redact::APPROVE_WARNING.to_owned());
        }
        lines
    }
}

fn view(value: Option<&Value>, scope: PolicyScope) -> ApprovalPolicyView {
    value
        .and_then(Value::as_object)
        .and_then(|entry| native_policy_view_in(entry, scope))
        .unwrap_or_default()
}

/// The policy change of a Codex entry for its final operation. `actual` is
/// the entry as read, `rendering` the current rendering of a desired
/// server, `desired` whether the server is still desired. Sync passes the
/// definition's scope through [`policy_changes_in`].
#[cfg(test)]
pub(super) fn policy_changes(
    operation: Operation,
    actual: Option<&RawEntry>,
    rendering: Option<&Rendered>,
    desired: bool,
) -> Option<PolicyChanges> {
    policy_changes_in(operation, actual, rendering, desired, PolicyScope::Native)
}

/// [`policy_changes`] for the policy keys of `scope`.
pub(super) fn policy_changes_in(
    operation: Operation,
    actual: Option<&RawEntry>,
    rendering: Option<&Rendered>,
    desired: bool,
    scope: PolicyScope,
) -> Option<PolicyChanges> {
    let actual = actual.map(RawEntry::value);
    let rendered = rendering.map(rendered_value);
    let (kind, before, after) = match operation {
        Operation::Add | Operation::Vanished => ("add", None, rendered.as_ref()),
        Operation::Update => ("update", actual, rendered.as_ref()),
        Operation::Remove => ("remove", actual, None),
        Operation::Drift if desired => ("drift", actual, rendered.as_ref()),
        Operation::Drift => ("drift", actual, None),
        _ => return None,
    };
    let (before, after) = (view(before, scope), view(after, scope));
    let changes = policy_diff(&before.policy(), &after.policy());
    let deny_changes = deny_diff(&before.disabled_tools, &after.disabled_tools);
    (!changes.is_empty() || !deny_changes.is_empty() || before.hidden != after.hidden).then_some(
        PolicyChanges {
            kind,
            take_over_preview: operation == Operation::Drift,
            before,
            after,
            changes,
            deny_changes,
        },
    )
}

/// A canonical Codex entry without the policy keys of `scope`.
fn without_policy(mut value: Value, scope: PolicyScope) -> Value {
    if let Value::Object(object) = &mut value {
        for key in scope.keys() {
            object.remove(*key);
        }
    }
    value
}

/// Whether a drifted Codex entry differs from the current rendering only in
/// `default_tools_approval_mode` and `tools` (canonical forms compared).
/// Sync passes the definition's scope through [`policy_only_drift_in`].
#[cfg(test)]
pub(super) fn policy_only_drift(
    adapter: &dyn Adapter,
    actual: Option<&RawEntry>,
    rendering: Option<&Rendered>,
) -> bool {
    policy_only_drift_in(adapter, actual, rendering, PolicyScope::Native)
}

/// [`policy_only_drift`] for the policy keys of `scope`: under a neutral
/// policy, a difference in `disabled_tools` is policy-only as well.
pub(super) fn policy_only_drift_in(
    adapter: &dyn Adapter,
    actual: Option<&RawEntry>,
    rendering: Option<&Rendered>,
    scope: PolicyScope,
) -> bool {
    let (Some(actual), Some(rendering)) = (actual, rendering) else {
        return false;
    };
    let actual = adapter.canonical_entry(actual.value());
    let rendered = adapter.canonical_entry(&rendered_value(rendering));
    actual != rendered && without_policy(actual, scope) == without_policy(rendered, scope)
}

/// The `disabled_tools` elements of a neutral `deny` that a drifted Codex
/// entry lacks, sorted, when that is its only difference from the current
/// rendering (canonical forms compared): the actual `disabled_tools` is the
/// rendered one with some elements left out, in order, and nothing else
/// differs (d-mcp ADR 0009, "Hand-removed Codex `deny`"). `None` for every other
/// difference (an added or reordered element, a changed `approval_mode`, any
/// non-policy key) and without a neutral `deny`
/// ([`Rendered::neutral_denies`] is empty under a native policy and under
/// local policy ownership).
pub(super) fn removed_denies(
    adapter: &dyn Adapter,
    actual: &ActualEntry,
    rendering: &Rendered,
) -> Option<Vec<String>> {
    if rendering.neutral_denies.is_empty() {
        return None;
    }
    let mut actual = adapter.canonical_entry(actual.value.as_ref()?.value());
    let mut rendered = adapter.canonical_entry(&rendered_value(rendering));
    let take = |value: &mut Value| match value.as_object_mut()?.remove(DISABLED_TOOLS_KEY) {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => Some(items),
        Some(_) => None,
    };
    let (have, want) = (take(&mut actual)?, take(&mut rendered)?);
    if actual != rendered {
        return None;
    }
    let mut kept = have.iter().peekable();
    let mut missing = Vec::new();
    for item in &want {
        if kept.peek() == Some(&item) {
            kept.next();
        } else {
            missing.push(item.as_str()?.to_owned());
        }
    }
    let only_missing = kept.next().is_none()
        && !missing.is_empty()
        && missing
            .iter()
            .all(|tool| rendering.neutral_denies.contains(tool));
    only_missing.then_some(missing)
}

/// The tool/mode pairs by which the actual entry differs from the
/// rendering: `field=mode` with the actual mode, `inherited` (`unset` for
/// the server default) where the actual entry has none.
pub(super) fn actual_pairs(changes: &PolicyChanges) -> Vec<String> {
    let mut pairs: Vec<String> = changes
        .changes
        .iter()
        .map(|change| {
            let absent = if change.tool.is_some() {
                "inherited"
            } else {
                "unset"
            };
            format!(
                "{}={}",
                change.field,
                change.before.map_or(absent, |mode| mode.as_str())
            )
        })
        .collect();
    pairs.extend(changes.deny_changes.iter().map(|change| {
        format!(
            "{DISABLED_TOOLS_KEY}: {}: {}",
            change.tool,
            if change.before { "listed" } else { "absent" }
        )
    }));
    if !changes.before.hidden.is_empty() {
        pairs.push("parts that are not shown".to_owned());
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rendering(value: Value) -> Rendered {
        Rendered {
            local_policy: None,
            entry: value
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            sent_hash: String::new(),
            gaps: Vec::new(),
            secret_env: None,
            neutral_denies: Vec::new(),
        }
    }

    #[test]
    fn kinds_follow_the_operation() {
        let actual =
            RawEntry::new(json!({"command": "x", "tools": {"web": {"approval_mode": "approve"}}}));
        let rendered = rendering(json!({"command": "x", "default_tools_approval_mode": "prompt"}));
        let add = policy_changes(Operation::Add, None, Some(&rendered), true).unwrap();
        assert_eq!((add.kind, add.take_over_preview), ("add", false));
        assert_eq!(add.changes.len(), 1);
        let update =
            policy_changes(Operation::Update, Some(&actual), Some(&rendered), true).unwrap();
        assert_eq!(update.changes.len(), 2);
        assert!(update.grants_approve());
        let remove = policy_changes(Operation::Remove, Some(&actual), None, false).unwrap();
        assert!(remove.after.tools.is_empty() && remove.after.default_mode.is_none());
        let drift = policy_changes(Operation::Drift, Some(&actual), Some(&rendered), true).unwrap();
        assert!(drift.take_over_preview);
        assert_eq!(drift.after.default_mode, update.after.default_mode);
        let gone = policy_changes(Operation::Drift, Some(&actual), Some(&rendered), false).unwrap();
        assert_eq!(gone.after, ApprovalPolicyView::default());
        assert_eq!(actual_pairs(&gone), ["tools.web.approval_mode=approve"]);
        assert_eq!(
            policy_changes(Operation::Held, Some(&actual), Some(&rendered), true),
            None
        );
        assert_eq!(
            policy_changes(Operation::Unchanged, Some(&actual), None, true),
            None
        );
        // No policy on either side: no change.
        let plain = rendering(json!({"command": "x"}));
        assert_eq!(
            policy_changes(Operation::Add, None, Some(&plain), true),
            None
        );
        let text = drift.text().join("\n");
        assert!(
            text.contains(
                "approval policy (drift, what `dalo mcp sync --take-over` would write): \
                 tools.web.approval_mode: approve -> inherited"
            ),
            "{text}"
        );
        assert!(
            text.ends_with(crate::mcp::redact::APPROVE_WARNING),
            "{text}"
        );
    }

    #[test]
    fn policy_only_drift_ignores_the_policy_keys_only() {
        let adapter = &crate::mcp::adapter::codex::CodexAdapter;
        let rendered = rendering(json!({"command": "x", "tool_timeout_sec": 30}));
        let policy = RawEntry::new(json!({"command": "x", "tool_timeout_sec": 30.0,
            "tools": {"web": {"approval_mode": "approve"}}}));
        assert!(policy_only_drift(adapter, Some(&policy), Some(&rendered)));
        let mixed = RawEntry::new(json!({"command": "y",
            "tools": {"web": {"approval_mode": "approve"}}}));
        assert!(!policy_only_drift(adapter, Some(&mixed), Some(&rendered)));
        let same = RawEntry::new(json!({"command": "x", "tool_timeout_sec": 30}));
        assert!(!policy_only_drift(adapter, Some(&same), Some(&rendered)));
        assert!(!policy_only_drift(adapter, None, Some(&rendered)));
    }

    #[test]
    fn disabled_tools_are_policy_only_under_a_neutral_policy() {
        let adapter = &crate::mcp::adapter::codex::CodexAdapter;
        let rendered = rendering(json!({"command": "x", "disabled_tools": ["a", "zap"]}));
        // A hand-removed deny: entry drift without a neutral policy,
        // policy-only drift under one.
        let removed = RawEntry::new(json!({"command": "x", "disabled_tools": ["a"]}));
        assert!(!policy_only_drift(adapter, Some(&removed), Some(&rendered)));
        assert!(!policy_only_drift_in(
            adapter,
            Some(&removed),
            Some(&rendered),
            PolicyScope::Native
        ));
        assert!(policy_only_drift_in(
            adapter,
            Some(&removed),
            Some(&rendered),
            PolicyScope::Neutral
        ));
        // Another difference stays entry drift.
        let mixed = RawEntry::new(json!({"command": "y", "disabled_tools": ["a"]}));
        assert!(!policy_only_drift_in(
            adapter,
            Some(&mixed),
            Some(&rendered),
            PolicyScope::Neutral
        ));
        let changes = policy_changes_in(
            Operation::Drift,
            Some(&removed),
            Some(&rendered),
            true,
            PolicyScope::Neutral,
        )
        .unwrap();
        assert!(changes.changes.is_empty());
        assert_eq!(changes.deny_changes.len(), 1);
        assert_eq!(changes.deny_changes[0].tool, "zap");
        assert!(!changes.deny_changes[0].before && changes.deny_changes[0].after);
        assert!(
            changes.text().join("\n").contains(
                "approval policy (drift, what `dalo mcp sync --take-over` would write): \
                 disabled_tools: zap: absent -> listed"
            ),
            "{:?}",
            changes.text()
        );
        // The native scope ignores `disabled_tools`, and its JSON is unchanged.
        assert_eq!(
            policy_changes(Operation::Drift, Some(&removed), Some(&rendered), true),
            None
        );
        let update = RawEntry::new(json!({"command": "x"}));
        let native = policy_changes(
            Operation::Update,
            Some(&update),
            Some(&rendering(
                json!({"command": "x", "tools": {"w": {"approval_mode": "prompt"}}}),
            )),
            true,
        )
        .unwrap();
        let json = serde_json::to_string(&native).unwrap();
        assert!(
            !json.contains("deny_changes") && !json.contains("disabled_tools"),
            "{json}"
        );
    }

    fn actual(value: Value) -> ActualEntry {
        ActualEntry {
            hash: String::new(),
            supported_style: true,
            preserved: std::collections::BTreeSet::new(),
            value: Some(RawEntry::new(value)),
        }
    }

    #[test]
    fn only_a_missing_neutral_deny_is_re_rendered() {
        let adapter = &crate::mcp::adapter::codex::CodexAdapter;
        let mut rendered = rendering(json!({"command": "x", "tool_timeout_sec": 30,
            "tools": {"r": {"approval_mode": "approve"}}, "disabled_tools": ["a", "zap"]}));
        rendered.neutral_denies = vec!["a".to_owned(), "zap".to_owned()];
        let with = |disabled: Value| {
            json!({"command": "x", "tool_timeout_sec": 30.0,
                "tools": {"r": {"approval_mode": "approve"}}, "disabled_tools": disabled})
        };
        let removed = |value: Value| removed_denies(adapter, &actual(value), &rendered);
        assert_eq!(removed(with(json!(["a"]))), Some(vec!["zap".to_owned()]));
        assert_eq!(
            removed(with(json!([]))),
            Some(vec!["a".to_owned(), "zap".to_owned()])
        );
        let mut absent = with(json!([]));
        absent.as_object_mut().unwrap().remove("disabled_tools");
        assert_eq!(removed(absent).map(|missing| missing.len()), Some(2));
        // Every other difference stays drift: nothing missing, an added or
        // reordered element, a changed mode, another key.
        assert_eq!(removed(with(json!(["a", "zap"]))), None);
        assert_eq!(removed(with(json!(["a", "b"]))), None);
        assert_eq!(removed(with(json!(["a", "zap", "b"]))), None);
        assert_eq!(removed(with(json!(["zap", "a"]))), None);
        assert_eq!(removed(with(json!("a"))), None);
        let mut mode = with(json!(["a"]));
        mode["tools"]["r"]["approval_mode"] = json!("prompt");
        assert_eq!(removed(mode), None);
        let mut command = with(json!(["a"]));
        command["command"] = json!("y");
        assert_eq!(removed(command), None);
        // Without a neutral deny (a native `disabled_tools`), never.
        rendered.neutral_denies.clear();
        assert_eq!(
            removed_denies(adapter, &actual(with(json!(["a"]))), &rendered),
            None
        );
    }

    #[test]
    fn an_update_that_drops_a_tools_last_rule_falls_back() {
        let update = |before: Value, after: Value| {
            policy_changes_in(
                Operation::Update,
                Some(&RawEntry::new(before)),
                Some(&rendering(after)),
                true,
                PolicyScope::Neutral,
            )
            .unwrap()
        };
        let deny = json!({"command": "x", "disabled_tools": ["a"]});
        let allow = json!({"command": "x", "tools": {"a": {"approval_mode": "approve"}}});
        let none = json!({"command": "x", "tools": {"b": {"approval_mode": "prompt"}}});
        assert!(!update(deny.clone(), allow.clone()).loses_a_rule());
        assert!(update(deny.clone(), none.clone()).loses_a_rule());
        assert!(update(allow.clone(), none).loses_a_rule());
        let changes = update(allow, deny);
        assert!(!changes.loses_a_rule());
        assert_eq!(
            actual_pairs(&changes),
            ["tools.a.approval_mode=approve", "disabled_tools: a: absent"]
        );
    }
}
