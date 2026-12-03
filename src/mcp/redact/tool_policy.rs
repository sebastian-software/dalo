//! The `tool_policy` part of the redacted definition views (d-mcp ADR 0009,
//! "Views and reports"): the neutral policy of a definition and its native
//! rendering per client, in the approval views (`approve`, `accept-risk`,
//! the refresh change set) and the adoption preview.
//!
//! Every tool name of a policy passed validation (`is_accepted_tool_name`,
//! the secret-shape rule included), so the names, their permissions, the
//! Codex keys they render (`tools.<tool>.approval_mode`, `disabled_tools`)
//! and the Claude Code rules (`mcp__<server>__<tool>`) may be shown, as the
//! Codex approval policy is. The JSON shape:
//!
//! ```json
//! { "limit_to": null,
//!   "tools": [ { "tool": "delete_repo", "permission": "deny" } ],
//!   "codex": { "tools": [], "disabled_tools": ["delete_repo"] },
//!   "claude": { "allow": [], "ask": [], "deny": ["mcp__gh__delete_repo"] },
//!   "notes": [] }
//! ```
//!
//! `codex` and `claude` are `null` for a client `limit_to` excludes; the
//! `notes` are the `note` gaps of the policy on each client's entry
//! ([`crate::mcp::definition::tool_policy::policy_notes`]). A view without
//! `tool_policy` has no `tool_policy` key at all, so every view of a
//! definition without it is unchanged.

use serde::Serialize;

use crate::mcp::adapter::codex::policy::{ApprovalMode, MODE_KEY, tool_field};
use crate::mcp::config::Harness;
use crate::mcp::definition::Definition;
use crate::mcp::definition::tool_policy::{Permission, claude_rule_name, policy_notes};

/// One tool of the neutral policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolPermissionView {
    /// The protocol tool name (an accepted name).
    pub tool: String,
    /// `allow`, `ask` or `deny`.
    pub permission: &'static str,
}

/// One rendered Codex tool mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodexToolView {
    /// The protocol tool name.
    pub tool: String,
    /// Its `tools.<tool>.approval_mode`.
    pub approval_mode: ApprovalMode,
}

/// The Codex rendering of a policy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CodexRenderingView {
    /// `tools.<tool>.approval_mode`, sorted by tool.
    pub tools: Vec<CodexToolView>,
    /// `disabled_tools`, sorted.
    pub disabled_tools: Vec<String>,
}

/// The Claude Code rendering of a policy: the rules per array.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ClaudeRulesView {
    /// `permissions.allow`, sorted.
    pub allow: Vec<String>,
    /// `permissions.ask`, sorted.
    pub ask: Vec<String>,
    /// `permissions.deny`, sorted.
    pub deny: Vec<String>,
}

/// One `note` of the policy on a client's entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyNoteView {
    /// The client.
    pub harness: Harness,
    /// `tool_policy.tools.<tool>`.
    pub field: String,
    /// Why.
    pub reason: String,
}

/// The neutral `tool_policy` of a definition and its rendering per client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolPolicyView {
    /// `limit_to`, sorted; `None` when absent (every client).
    pub limit_to: Option<Vec<Harness>>,
    /// The tools and their permissions, sorted by tool.
    pub tools: Vec<ToolPermissionView>,
    /// The Codex rendering; `None` when `limit_to` excludes Codex.
    pub codex: Option<CodexRenderingView>,
    /// The Claude Code rendering; `None` when `limit_to` excludes it.
    pub claude: Option<ClaudeRulesView>,
    /// The `note`s on each client's entry, Codex first.
    pub notes: Vec<PolicyNoteView>,
}

impl ToolPolicyView {
    /// The view of a definition's `tool_policy`; `None` without one.
    #[must_use]
    pub fn of(definition: &Definition) -> Option<Self> {
        let policy = definition.tool_policy.as_ref()?;
        let tools = policy
            .tools
            .iter()
            .map(|(tool, permission)| ToolPermissionView {
                tool: tool.clone(),
                permission: permission.as_str(),
            })
            .collect();
        let codex = policy.reaches(Harness::Codex).then(|| {
            let mut view = CodexRenderingView::default();
            for (tool, permission) in &policy.tools {
                let mode = match permission {
                    Permission::Allow => ApprovalMode::Approve,
                    Permission::Ask => ApprovalMode::Prompt,
                    Permission::Deny => {
                        view.disabled_tools.push(tool.clone());
                        continue;
                    }
                };
                view.tools.push(CodexToolView {
                    tool: tool.clone(),
                    approval_mode: mode,
                });
            }
            view
        });
        let claude = policy.reaches(Harness::Claude).then(|| {
            let mut view = ClaudeRulesView::default();
            for (tool, permission) in &policy.tools {
                let rules = match permission {
                    Permission::Allow => &mut view.allow,
                    Permission::Ask => &mut view.ask,
                    Permission::Deny => &mut view.deny,
                };
                rules.push(claude_rule_name(&definition.name, tool));
            }
            for rules in [&mut view.allow, &mut view.ask, &mut view.deny] {
                rules.sort();
            }
            view
        });
        let notes = [Harness::Codex, Harness::Claude]
            .into_iter()
            .flat_map(|harness| {
                policy_notes(&definition.name, policy, harness)
                    .into_iter()
                    .map(move |note| PolicyNoteView {
                        harness,
                        field: note.field,
                        reason: note.reason,
                    })
            })
            .collect();
        Some(Self {
            limit_to: policy
                .limit_to
                .as_ref()
                .map(|harnesses| harnesses.iter().copied().collect()),
            tools,
            codex,
            claude,
            notes,
        })
    }

    /// The parts of the one-line text form: `tool_policy=<tool>:<permission>,...`,
    /// `limit_to=<harness>,...`, the Codex keys (`codex=<key>=<value>,...`)
    /// and the Claude Code rules (`claude=<array>:<rule>,...`).
    #[must_use]
    pub fn text_parts(&self) -> Vec<String> {
        let mut parts = vec![format!(
            "tool_policy={}",
            self.tools
                .iter()
                .map(|tool| format!("{}:{}", tool.tool, tool.permission))
                .collect::<Vec<_>>()
                .join(",")
        )];
        if let Some(limit_to) = &self.limit_to {
            parts.push(format!(
                "limit_to={}",
                limit_to
                    .iter()
                    .map(|harness| harness.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if let Some(codex) = &self.codex {
            let mut keys: Vec<String> = codex
                .tools
                .iter()
                .map(|tool| {
                    format!(
                        "{}={}",
                        tool_field("", &tool.tool, Some(MODE_KEY)),
                        tool.approval_mode.as_str()
                    )
                })
                .collect();
            if !codex.disabled_tools.is_empty() {
                keys.push(format!("disabled_tools={}", codex.disabled_tools.join("|")));
            }
            parts.push(format!("codex={}", keys.join(",")));
        }
        if let Some(claude) = &self.claude {
            let rules: Vec<String> = [
                ("allow", &claude.allow),
                ("ask", &claude.ask),
                ("deny", &claude.deny),
            ]
            .into_iter()
            .flat_map(|(array, rules)| rules.iter().map(move |rule| format!("{array}:{rule}")))
            .collect();
            parts.push(format!("claude={}", rules.join(",")));
        }
        parts
    }

    /// One text line per note: `note (<harness>): <field>: <reason>`.
    #[must_use]
    pub fn note_lines(&self) -> Vec<String> {
        self.notes
            .iter()
            .map(|note| {
                format!(
                    "note ({}): {}: {}",
                    note.harness.as_str(),
                    note.field,
                    note.reason
                )
            })
            .collect()
    }
}

/// The warning line for a neutral `allow` that is new (in `approve`
/// against the approved hashes, in `source refresh` pin to pin).
#[must_use]
pub fn new_allow_warning(tool: &str) -> String {
    format!(
        "new `allow` in tool_policy: {tool}: the harnesses call this tool without asking for approval"
    )
}

/// One tool whose neutral permission differs between two definitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolPermissionChange {
    /// The protocol tool name (an accepted name).
    pub tool: String,
    /// `allow`, `ask` or `deny` before; `None` when the tool is not listed.
    pub before: Option<&'static str>,
    /// `allow`, `ask` or `deny` after; `None` when the tool is not listed.
    pub after: Option<&'static str>,
}

/// A changed `limit_to`: each side sorted, `None` when absent (every
/// client).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LimitToChange {
    /// `limit_to` before.
    pub before: Option<Vec<Harness>>,
    /// `limit_to` after.
    pub after: Option<Vec<Harness>>,
}

/// How the neutral `tool_policy` changed between two definitions (the
/// pin-to-pin diff of `source refresh`): the tools whose permission was
/// added, removed or changed, sorted by tool, and a changed `limit_to`
/// (`None` when unchanged). A definition without `tool_policy` counts as an
/// empty policy without `limit_to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolPolicyChanges {
    /// The changed tools.
    pub tools: Vec<ToolPermissionChange>,
    /// The changed `limit_to`, or `None`.
    pub limit_to: Option<LimitToChange>,
}

impl ToolPolicyChanges {
    /// The diff of `before` against `after`; `None` when neither has
    /// `tool_policy` or both have the same one. Only accepted tool names
    /// are shown (validation admits no other).
    #[must_use]
    pub fn between(before: &Definition, after: &Definition) -> Option<Self> {
        let (old, new) = (before.tool_policy.as_ref(), after.tool_policy.as_ref());
        if old.is_none() && new.is_none() {
            return None;
        }
        let permission = |policy: Option<&crate::mcp::definition::ToolPolicy>, tool: &str| {
            policy
                .and_then(|policy| policy.tools.get(tool))
                .map(|permission| permission.as_str())
        };
        let names: std::collections::BTreeSet<&String> = old
            .iter()
            .chain(new.iter())
            .flat_map(|policy| policy.tools.keys())
            .filter(|tool| crate::mcp::adapter::codex::policy::is_accepted_tool_name(tool))
            .collect();
        let tools: Vec<ToolPermissionChange> = names
            .into_iter()
            .filter_map(|tool| {
                let (before, after) = (permission(old, tool), permission(new, tool));
                (before != after).then(|| ToolPermissionChange {
                    tool: tool.clone(),
                    before,
                    after,
                })
            })
            .collect();
        let limit = |policy: Option<&crate::mcp::definition::ToolPolicy>| {
            policy
                .and_then(|policy| policy.limit_to.as_ref())
                .map(|limit| limit.iter().copied().collect::<Vec<_>>())
        };
        let (old_limit, new_limit) = (limit(old), limit(new));
        let limit_to = (old_limit != new_limit).then_some(LimitToChange {
            before: old_limit,
            after: new_limit,
        });
        (!tools.is_empty() || limit_to.is_some()).then_some(Self { tools, limit_to })
    }

    /// The tools that become `allow`, sorted.
    #[must_use]
    pub fn new_allows(&self) -> Vec<&str> {
        self.tools
            .iter()
            .filter(|change| change.after == Some(Permission::Allow.as_str()))
            .map(|change| change.tool.as_str())
            .collect()
    }

    /// The text lines: `tool_policy: <tool>: <before> -> <after>` (`absent`
    /// for an unlisted tool) and `tool_policy: limit_to: <before> ->
    /// <after>` (`all` when absent).
    #[must_use]
    pub fn text(&self) -> Vec<String> {
        let limit = |limit: &Option<Vec<Harness>>| {
            limit.as_ref().map_or_else(
                || "all".to_owned(),
                |limit| {
                    limit
                        .iter()
                        .map(|harness| harness.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                },
            )
        };
        self.tools
            .iter()
            .map(|change| {
                format!(
                    "tool_policy: {}: {} -> {}",
                    change.tool,
                    change.before.unwrap_or("absent"),
                    change.after.unwrap_or("absent")
                )
            })
            .chain(self.limit_to.iter().map(|change| {
                format!(
                    "tool_policy: limit_to: {} -> {}",
                    limit(&change.before),
                    limit(&change.after)
                )
            }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn definition(policy: &str) -> Definition {
        crate::mcp::definition::parse_definition(
            &format!(
                "name = \"gh\"\n[transport]\ntype = \"stdio\"\ncommand = \"gh-mcp\"\n{policy}"
            ),
            "gh",
        )
        .unwrap()
    }

    #[test]
    fn the_view_shows_the_policy_and_its_rendering_per_client() {
        let both = definition(
            "[tool_policy.tools]\nread_file = \"allow\"\nwrite_file = \"ask\"\ndelete_repo = \"deny\"\n\"a.b\" = \"deny\"\n",
        );
        let view = ToolPolicyView::of(&both).unwrap();
        assert_eq!(
            serde_json::to_value(&view).unwrap(),
            json!({
                "limit_to": null,
                "tools": [
                    { "tool": "a.b", "permission": "deny" },
                    { "tool": "delete_repo", "permission": "deny" },
                    { "tool": "read_file", "permission": "allow" },
                    { "tool": "write_file", "permission": "ask" }
                ],
                "codex": {
                    "tools": [
                        { "tool": "read_file", "approval_mode": "approve" },
                        { "tool": "write_file", "approval_mode": "prompt" }
                    ],
                    "disabled_tools": ["a.b", "delete_repo"]
                },
                "claude": {
                    "allow": ["mcp__gh__read_file"],
                    "ask": ["mcp__gh__write_file"],
                    "deny": ["mcp__gh__a_b", "mcp__gh__delete_repo"]
                },
                "notes": [ {
                    "harness": "claude",
                    "field": "tool_policy.tools.\"a.b\"",
                    "reason": "Claude Code normalizes the tool name `a.b` to `a_b`: the `deny` rule `mcp__gh__a_b` also matches a tool named `a_b`"
                } ]
            })
        );
        assert_eq!(
            view.text_parts(),
            [
                "tool_policy=a.b:deny,delete_repo:deny,read_file:allow,write_file:ask",
                "codex=tools.read_file.approval_mode=approve,tools.write_file.approval_mode=prompt,disabled_tools=a.b|delete_repo",
                "claude=allow:mcp__gh__read_file,ask:mcp__gh__write_file,deny:mcp__gh__a_b,deny:mcp__gh__delete_repo",
            ]
        );
        assert_eq!(view.note_lines().len(), 1);
        assert!(view.note_lines()[0].starts_with("note (claude): tool_policy.tools.\"a.b\": "));
    }

    #[test]
    fn an_excluded_client_has_no_rendering_but_notes() {
        let codex_only = definition(
            "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\nzap = \"deny\"\n",
        );
        let view = ToolPolicyView::of(&codex_only).unwrap();
        assert_eq!(view.limit_to, Some(vec![Harness::Codex]));
        assert!(view.claude.is_none());
        assert_eq!(view.codex.as_ref().unwrap().disabled_tools, ["zap"]);
        assert_eq!(view.notes.len(), 1);
        assert_eq!(view.notes[0].harness, Harness::Claude);
        assert!(view.text_parts().contains(&"limit_to=codex".to_owned()));
        assert!(ToolPolicyView::of(&definition("")).is_none());
    }

    #[test]
    fn the_pin_to_pin_diff_lists_changed_tools_and_limit_to() {
        let plain = definition("");
        let old =
            definition("[tool_policy.tools]\nread = \"ask\"\nkeep = \"deny\"\ngone = \"allow\"\n");
        let new = definition(
            "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\nread = \"allow\"\nkeep = \"deny\"\nadded = \"deny\"\n",
        );
        assert_eq!(ToolPolicyChanges::between(&plain, &plain), None);
        assert_eq!(ToolPolicyChanges::between(&old, &old), None);
        let changes = ToolPolicyChanges::between(&old, &new).unwrap();
        assert_eq!(
            serde_json::to_value(&changes).unwrap(),
            json!({
                "tools": [
                    {"tool": "added", "before": null, "after": "deny"},
                    {"tool": "gone", "before": "allow", "after": null},
                    {"tool": "read", "before": "ask", "after": "allow"},
                ],
                "limit_to": {"before": null, "after": ["codex"]},
            })
        );
        assert_eq!(
            changes.text(),
            [
                "tool_policy: added: absent -> deny",
                "tool_policy: gone: allow -> absent",
                "tool_policy: read: ask -> allow",
                "tool_policy: limit_to: all -> codex",
            ]
        );
        assert_eq!(changes.new_allows(), ["read"]);
        assert!(new_allow_warning("read").starts_with("new `allow` in tool_policy: read: "));
        // A dropped policy lists every tool as removed.
        let dropped = ToolPolicyChanges::between(&old, &plain).unwrap();
        assert_eq!(dropped.tools.len(), 3);
        assert!(dropped.tools.iter().all(|change| change.after.is_none()));
        assert_eq!(dropped.limit_to, None);
    }
}
