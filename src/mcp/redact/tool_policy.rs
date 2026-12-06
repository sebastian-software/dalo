//! The `tool_policy` part of the redacted definition views: the neutral policy of a definition and its native
//! rendering per client, in the approval views (`approve`, `accept-risk`)
//! and the adoption preview.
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
/// against the approved hashes).
pub fn new_allow_warning(tool: &str) -> String {
    format!(
        "new `allow` in tool_policy: {tool}: the harnesses call this tool without asking for approval"
    )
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
    fn the_view_should_show_the_policy_and_its_rendering_per_client() {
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
    fn an_excluded_client_should_have_no_rendering_but_notes() {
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
    fn new_should_allow_warnings_name_the_tool() {
        assert!(new_allow_warning("read").starts_with("new `allow` in tool_policy: read: "));
    }
}
