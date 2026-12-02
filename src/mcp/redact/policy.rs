//! The approval-policy part of the redacted views: the one place that turns a
//! Codex tool approval policy into output.
//!
//! A policy is read through the shared validator
//! ([`crate::mcp::adapter::codex::policy`]), from the raw native entry
//! ([`native_policy_view`]) or from a definition
//! ([`definition_policy_view`]), independent of every other field. Only
//! enum-valid modes and accepted tool names are shown. A part that fails the
//! validator (a mode outside the enum, a nested key other than
//! `approval_mode`, an unsafe tool name) and `output_token_limit` are named
//! in [`ApprovalPolicyView::hidden`] by their field path only
//! ([`crate::mcp::adapter::codex::policy::PolicyProblem::field`]), which never
//! carries the value, the key or a rejected name.
//!
//! The JSON shape, identical in every surface (inventory, adoption, the
//! approval views and the sync report):
//!
//! ```json
//! { "default_mode": "prompt",
//!   "tools": [ { "tool": "web_fetch", "mode": "approve" } ],
//!   "hidden": [] }
//! ```
//!
//! `default_mode` is `null` when the server default is absent (Codex reads
//! it as `auto`); `tools` is sorted by name. A view without a policy carries
//! `null` instead of this object. A change between two policies is a list of
//! [`PolicyChange`]s ([`policy_diff`]).
//!
//! Under a neutral `tool_policy` ([`PolicyScope::Neutral`]), the `deny`
//! rules live in the native `disabled_tools`, so the views read it as part
//! of the policy: [`ApprovalPolicyView::disabled_tools`] holds its accepted
//! names, and a change of it is a [`DenyChange`] ([`deny_diff`]). A
//! definition's view then shows its Codex rendering
//! ([`policy::neutral_overrides`]). Without `tool_policy` nothing of this
//! applies, and every output stays as it was. The JSON shape of the deny
//! parts is the one ADR 0009 decided in phase 4 (open question 6):
//! `disabled_tools` in a view and `deny_changes` of
//! `{ "tool", "before", "after" }`, both left out when empty.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::mcp::adapter::codex::policy::{
    self, ApprovalMode, ApprovalPolicy, DEFAULT_MODE_KEY, DISABLED_TOOLS_KEY, MODE_KEY,
    PolicyCheck, PolicyScope, TOOLS_KEY, tool_field,
};
use crate::mcp::definition::Definition;

/// The line every text view adds below a policy that contains `approve`.
pub const APPROVE_WARNING: &str = "`approve`: Codex calls these tools without asking for approval.";

/// What a text view shows for an absent server default.
const UNSET: &str = "unset";
/// What a text view shows for an absent tool mode.
const INHERITED: &str = "inherited";

/// One tool and its mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolModeView {
    /// The exact tool name; only an accepted name
    /// ([`policy::is_accepted_tool_name`]).
    pub tool: String,
    /// Its mode.
    pub mode: ApprovalMode,
}

/// The visible approval policy of an entry or definition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApprovalPolicyView {
    /// The server default; `None` when absent.
    pub default_mode: Option<ApprovalMode>,
    /// The per-tool modes, sorted by tool name.
    pub tools: Vec<ToolModeView>,
    /// The field paths of policy parts that are present but not shown
    /// (invalid parts and `output_token_limit`), sorted.
    pub hidden: Vec<String>,
    /// Under a neutral policy only: the accepted tool names of
    /// `disabled_tools` (the `deny` rules), sorted and deduplicated; always
    /// empty, and left out of the JSON, otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled_tools: Vec<String>,
}

impl ApprovalPolicyView {
    /// The view of a validated policy.
    #[must_use]
    pub fn from_policy(policy: &ApprovalPolicy) -> Self {
        Self {
            default_mode: policy.default_mode,
            tools: policy
                .tools
                .iter()
                .map(|(tool, mode)| ToolModeView {
                    tool: tool.clone(),
                    mode: *mode,
                })
                .collect(),
            hidden: Vec::new(),
            disabled_tools: Vec::new(),
        }
    }

    /// The view of a checked policy: its valid parts, and its problems as
    /// hidden field paths.
    #[must_use]
    pub fn from_check(check: &PolicyCheck) -> Self {
        let mut view = Self::from_policy(&check.policy);
        let mut hidden: Vec<String> = check
            .problems
            .iter()
            .map(|problem| problem.field(""))
            .collect();
        hidden.sort();
        hidden.dedup();
        view.hidden = hidden;
        view
    }

    /// The validated policy the view shows (without the hidden parts).
    #[must_use]
    pub fn policy(&self) -> ApprovalPolicy {
        ApprovalPolicy {
            default_mode: self.default_mode,
            tools: self
                .tools
                .iter()
                .map(|item| (item.tool.clone(), item.mode))
                .collect(),
        }
    }

    /// Whether the view shows `approve`, as server default or for a tool.
    #[must_use]
    pub fn grants_approve(&self) -> bool {
        self.policy().grants_approve()
    }

    /// The shown modes as `field=mode` pairs, server default first:
    /// `default_tools_approval_mode=prompt`,
    /// `tools."a.b".approval_mode=approve`; then, under a neutral policy,
    /// one `disabled_tools=<tool>` pair per denied tool.
    #[must_use]
    pub fn pairs(&self) -> Vec<String> {
        let mut pairs = pairs(&self.policy());
        pairs.extend(
            self.disabled_tools
                .iter()
                .map(|tool| format!("{DISABLED_TOOLS_KEY}={tool}")),
        );
        pairs
    }

    /// The one-word text form: the [`Self::pairs`] joined by `,`; empty when
    /// no mode is shown.
    #[must_use]
    pub fn text(&self) -> String {
        self.pairs().join(",")
    }
}

/// The `field=mode` pairs of a policy, server default first, then the tools
/// in sorted order.
#[must_use]
pub fn pairs(policy: &ApprovalPolicy) -> Vec<String> {
    let mut pairs = Vec::new();
    if let Some(mode) = policy.default_mode {
        pairs.push(format!("{DEFAULT_MODE_KEY}={}", mode.as_str()));
    }
    for (tool, mode) in &policy.tools {
        pairs.push(format!(
            "{}={}",
            tool_field("", tool, Some(MODE_KEY)),
            mode.as_str()
        ));
    }
    pairs
}

/// Whether a native entry or override table has any policy key of `scope`.
fn has_policy_key(table: &Map<String, Value>, scope: PolicyScope) -> bool {
    scope.keys().iter().any(|key| table.contains_key(*key))
}

/// The `disabled_tools` of a table as policy parts: the accepted names,
/// sorted and deduplicated, and whether any part is not shown (a value that
/// is not an array, an item that is not a string, a rejected name).
fn disabled_tools(table: &Map<String, Value>) -> (Vec<String>, bool) {
    let Some(value) = table.get(DISABLED_TOOLS_KEY) else {
        return (Vec::new(), false);
    };
    let Some(items) = value.as_array() else {
        return (Vec::new(), true);
    };
    let mut hidden = false;
    let mut names: Vec<String> = items
        .iter()
        .filter_map(|item| {
            let name = item
                .as_str()
                .filter(|name| policy::is_accepted_tool_name(name));
            hidden |= name.is_none();
            name.map(str::to_owned)
        })
        .collect();
    names.sort();
    names.dedup();
    (names, hidden)
}

fn view_of(
    table: &Map<String, Value>,
    scope: PolicyScope,
    check: &PolicyCheck,
) -> Option<ApprovalPolicyView> {
    let (disabled, disabled_hidden) = match scope {
        PolicyScope::Native => (Vec::new(), false),
        PolicyScope::Neutral => disabled_tools(table),
    };
    // Only empty tables: no effect, nothing to show.
    let shows = !check.policy.is_empty()
        || !check.problems.is_empty()
        || !disabled.is_empty()
        || disabled_hidden;
    shows.then(|| {
        let mut view = ApprovalPolicyView::from_check(check);
        view.disabled_tools = disabled;
        if disabled_hidden {
            view.hidden.push(DISABLED_TOOLS_KEY.to_owned());
            view.hidden.sort();
            view.hidden.dedup();
        }
        view
    })
}

/// The policy view of a raw native Codex entry; `None` when the entry sets
/// no policy (or only empty tool tables).
#[must_use]
pub fn native_policy_view(entry: &Map<String, Value>) -> Option<ApprovalPolicyView> {
    native_policy_view_in(entry, PolicyScope::Native)
}

/// [`native_policy_view`] for the policy keys of `scope`: under
/// [`PolicyScope::Neutral`] it also reads `disabled_tools`.
#[must_use]
pub fn native_policy_view_in(
    entry: &Map<String, Value>,
    scope: PolicyScope,
) -> Option<ApprovalPolicyView> {
    has_policy_key(entry, scope)
        .then(|| policy::check_native(entry))
        .and_then(|check| view_of(entry, scope, &check))
}

/// The policy of a raw native Codex entry: its valid parts only; empty
/// without a policy.
#[must_use]
pub fn native_policy(entry: &Value) -> ApprovalPolicy {
    entry
        .as_object()
        .map(|entry| policy::check_native(entry).policy)
        .unwrap_or_default()
}

/// The policy view of a definition's `harness.codex` override table; `None`
/// when the definition sets no policy. A definition with `tool_policy`
/// shows the Codex rendering of it ([`policy::neutral_overrides`]); `None`
/// when that policy does not reach Codex.
#[must_use]
pub fn definition_policy_view(definition: &Definition) -> Option<ApprovalPolicyView> {
    let scope = PolicyScope::of(definition);
    let rendered;
    let table = match &definition.tool_policy {
        Some(neutral) => {
            rendered = policy::neutral_overrides(neutral);
            &rendered
        }
        None => definition.overrides.get("codex")?,
    };
    has_policy_key(table, scope)
        .then(|| policy::check_definition(Some(table)))
        .and_then(|check| view_of(table, scope, &check))
}

/// Whether a definition's override key `key` of `harness` is part of a
/// valid approval policy, whose values the views show.
pub(super) fn shown_override(definition: &Definition, harness: &str, key: &str) -> bool {
    if harness == "codex" && key == crate::mcp::adapter::codex::ownership::OWNERSHIP_KEY {
        return true;
    }
    harness == "codex"
        && (key == DEFAULT_MODE_KEY || key == TOOLS_KEY)
        && definition_policy_view(definition).is_some_and(|view| view.hidden.is_empty())
}

/// One changed mode between two policies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyChange {
    /// The native field: `default_tools_approval_mode` or
    /// `tools.<tool>.approval_mode` (through [`tool_field`]).
    pub field: String,
    /// The tool; `None` for the server default.
    pub tool: Option<String>,
    /// The mode before; `None` when absent (inherited).
    pub before: Option<ApprovalMode>,
    /// The mode after; `None` when absent (a return to inheritance).
    pub after: Option<ApprovalMode>,
}

impl PolicyChange {
    /// `field: before -> after`, with `unset` for an absent server default
    /// and `inherited` for an absent tool mode.
    #[must_use]
    pub fn text(&self) -> String {
        let absent = if self.tool.is_some() {
            INHERITED
        } else {
            UNSET
        };
        let show = |mode: Option<ApprovalMode>| mode.map_or(absent, ApprovalMode::as_str);
        format!(
            "{}: {} -> {}",
            self.field,
            show(self.before),
            show(self.after)
        )
    }
}

/// One tool added to or removed from `disabled_tools` under a neutral
/// policy: a `deny` rule that appears or disappears.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DenyChange {
    /// The accepted tool name.
    pub tool: String,
    /// Whether the tool is denied before.
    pub before: bool,
    /// Whether the tool is denied after.
    pub after: bool,
}

impl DenyChange {
    /// `disabled_tools: <tool>: listed -> absent` (or the reverse).
    #[must_use]
    pub fn text(&self) -> String {
        let show = |listed: bool| if listed { "listed" } else { "absent" };
        format!(
            "{DISABLED_TOOLS_KEY}: {}: {} -> {}",
            self.tool,
            show(self.before),
            show(self.after)
        )
    }
}

/// The tools by which two `disabled_tools` lists ([`ApprovalPolicyView::
/// disabled_tools`]) differ, sorted by name. Empty when they are equal, and
/// always empty outside a neutral policy.
#[must_use]
pub fn deny_diff(before: &[String], after: &[String]) -> Vec<DenyChange> {
    let tools: std::collections::BTreeSet<&String> = before.iter().chain(after).collect();
    tools
        .into_iter()
        .filter_map(|tool| {
            let (old, new) = (before.contains(tool), after.contains(tool));
            (old != new).then(|| DenyChange {
                tool: tool.clone(),
                before: old,
                after: new,
            })
        })
        .collect()
}

/// The modes that differ between two policies: additions, changes, removals
/// and returns to inheritance; the server default first, then the tools in
/// sorted order. Empty when the policies are equal.
#[must_use]
pub fn policy_diff(before: &ApprovalPolicy, after: &ApprovalPolicy) -> Vec<PolicyChange> {
    let mut changes = Vec::new();
    if before.default_mode != after.default_mode {
        changes.push(PolicyChange {
            field: DEFAULT_MODE_KEY.to_owned(),
            tool: None,
            before: before.default_mode,
            after: after.default_mode,
        });
    }
    let tools: std::collections::BTreeSet<&String> =
        before.tools.keys().chain(after.tools.keys()).collect();
    for tool in tools {
        let (old, new) = (
            before.tools.get(tool).copied(),
            after.tools.get(tool).copied(),
        );
        if old != new {
            changes.push(PolicyChange {
                field: tool_field("", tool, Some(MODE_KEY)),
                tool: Some(tool.clone()),
                before: old,
                after: new,
            });
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn native_views_show_valid_parts_and_name_the_rest() {
        let view = native_policy_view(&object(json!({
            "command": "CANARY",
            "default_tools_approval_mode": "prompt",
            "tools": {
                "a.b": {"approval_mode": "approve"},
                "web": {"approval_mode": "auto", "output_token_limit": 5},
                "ghp_CANARYabcdefghijklmnopqrstuvwxyz0123": {"approval_mode": "approve"},
                "odd": {"approval_mode": "ghp_CANARYabcdefghijklmnopqrstuvwxyz0123", "CANARY_KEY": 1},
                "empty": {},
            },
        })))
        .unwrap();
        assert_eq!(view.default_mode, Some(ApprovalMode::Prompt));
        assert_eq!(
            view.tools,
            [
                ToolModeView {
                    tool: "a.b".to_owned(),
                    mode: ApprovalMode::Approve
                },
                ToolModeView {
                    tool: "web".to_owned(),
                    mode: ApprovalMode::Auto
                },
            ]
        );
        assert_eq!(
            view.hidden,
            [
                "tools",
                "tools.odd",
                "tools.odd.approval_mode",
                "tools.web.output_token_limit"
            ]
        );
        assert!(view.grants_approve());
        assert_eq!(
            view.text(),
            "default_tools_approval_mode=prompt,tools.\"a.b\".approval_mode=approve,tools.web.approval_mode=auto"
        );
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("CANARY"), "{json}");
        assert!(
            json.starts_with(
                "{\"default_mode\":\"prompt\",\"tools\":[{\"tool\":\"a.b\",\"mode\":\"approve\"}"
            ),
            "{json}"
        );
        // No policy, or only empty tables: no view.
        assert_eq!(native_policy_view(&object(json!({"command": "x"}))), None);
        assert_eq!(
            native_policy_view(&object(json!({"tools": {"a": {}}}))),
            None
        );
        // Only an invalid mode: a view that names it, without its value.
        let invalid = native_policy_view(&object(
            json!({"default_tools_approval_mode": "ghp_CANARYabcdefghijklmnopqrstuvwxyz0123"}),
        ))
        .unwrap();
        assert_eq!(invalid.hidden, ["default_tools_approval_mode"]);
        assert!(!format!("{invalid:?}").contains("CANARY"));
    }

    #[test]
    fn diffs_name_additions_changes_removals_and_inheritance() {
        let before = ApprovalPolicy {
            default_mode: Some(ApprovalMode::Prompt),
            tools: [
                ("a.b".to_owned(), ApprovalMode::Approve),
                ("keep".to_owned(), ApprovalMode::Writes),
                ("web".to_owned(), ApprovalMode::Auto),
            ]
            .into(),
        };
        let after = ApprovalPolicy {
            default_mode: None,
            tools: [
                ("keep".to_owned(), ApprovalMode::Writes),
                ("new".to_owned(), ApprovalMode::Prompt),
                ("web".to_owned(), ApprovalMode::Approve),
            ]
            .into(),
        };
        let texts: Vec<String> = policy_diff(&before, &after)
            .iter()
            .map(PolicyChange::text)
            .collect();
        assert_eq!(
            texts,
            [
                "default_tools_approval_mode: prompt -> unset",
                "tools.\"a.b\".approval_mode: approve -> inherited",
                "tools.new.approval_mode: inherited -> prompt",
                "tools.web.approval_mode: auto -> approve",
            ]
        );
        assert!(policy_diff(&before, &before).is_empty());
        assert_eq!(
            pairs(&after),
            [
                "tools.keep.approval_mode=writes",
                "tools.new.approval_mode=prompt",
                "tools.web.approval_mode=approve"
            ]
        );
    }

    #[test]
    fn disabled_tools_are_policy_under_a_neutral_policy_only() {
        let entry = object(json!({
            "command": "x",
            "disabled_tools": ["zap", "a.drop", "ghp_CANARYabcdefghijklmnopqrstuvwxyz0123", 1, "zap"],
        }));
        // Without a neutral policy, `disabled_tools` is no policy key.
        assert_eq!(native_policy_view(&entry), None);
        assert_eq!(
            native_policy_view_in(&entry, PolicyScope::Native),
            native_policy_view(&entry)
        );
        let view = native_policy_view_in(&entry, PolicyScope::Neutral).unwrap();
        assert_eq!(view.disabled_tools, ["a.drop", "zap"]);
        assert_eq!(view.hidden, ["disabled_tools"]);
        assert_eq!(
            view.pairs(),
            ["disabled_tools=a.drop", "disabled_tools=zap"]
        );
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("CANARY"), "{json}");
        let not_an_array = native_policy_view_in(
            &object(json!({"disabled_tools": "zap"})),
            PolicyScope::Neutral,
        )
        .unwrap();
        assert_eq!(not_an_array.hidden, ["disabled_tools"]);
        assert!(not_an_array.disabled_tools.is_empty());
        // A view without deny parts keeps its JSON shape.
        let plain = native_policy_view_in(
            &object(json!({"tools": {"web": {"approval_mode": "prompt"}}})),
            PolicyScope::Neutral,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"default_mode":null,"tools":[{"tool":"web","mode":"prompt"}],"hidden":[]}"#
        );
    }

    #[test]
    fn definition_views_show_the_codex_rendering_of_a_neutral_policy() {
        let base = "name = \"gh\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n";
        let neutral = crate::mcp::definition::parse_definition(
            &format!(
                "{base}[tool_policy.tools]\nread = \"allow\"\nwrite = \"ask\"\nzap = \"deny\"\n"
            ),
            "gh",
        )
        .unwrap();
        let view = definition_policy_view(&neutral).unwrap();
        assert_eq!(view.default_mode, None);
        assert_eq!(
            view.tools,
            [
                ToolModeView {
                    tool: "read".to_owned(),
                    mode: ApprovalMode::Approve
                },
                ToolModeView {
                    tool: "write".to_owned(),
                    mode: ApprovalMode::Prompt
                },
            ]
        );
        assert_eq!(view.disabled_tools, ["zap"]);
        assert!(view.hidden.is_empty());
        let claude_only = crate::mcp::definition::parse_definition(
            &format!("{base}[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\nzap = \"deny\"\n"),
            "gh",
        )
        .unwrap();
        assert_eq!(definition_policy_view(&claude_only), None);
        // A native `disabled_tools` stays an ordinary override key.
        let native = crate::mcp::definition::parse_definition(
            &format!("{base}[harness.codex]\ndisabled_tools = [\"zap\"]\n"),
            "gh",
        )
        .unwrap();
        assert_eq!(definition_policy_view(&native), None);
    }

    #[test]
    fn deny_diffs_name_added_and_removed_tools() {
        let before = vec!["a".to_owned(), "keep".to_owned()];
        let after = vec!["b".to_owned(), "keep".to_owned()];
        let texts: Vec<String> = deny_diff(&before, &after)
            .iter()
            .map(DenyChange::text)
            .collect();
        assert_eq!(
            texts,
            [
                "disabled_tools: a: listed -> absent",
                "disabled_tools: b: absent -> listed"
            ]
        );
        assert!(deny_diff(&before, &before).is_empty());
    }
}
