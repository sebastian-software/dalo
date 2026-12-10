//! The neutral per-tool permission policy: the optional top-level
//! `[tool_policy]` section of a definition.
//!
//! ```toml
//! [tool_policy]
//! limit_to = ["codex", "claude"]   # optional
//! [tool_policy.tools]
//! read_file = "allow"
//! write_file = "ask"
//! delete_repo = "deny"
//! ```
//!
//! The walker (`walk`) parses and validates the section; this module holds
//! the model and the pure Claude Code naming rules the validation needs.
//! `tool_policy` is never merged into the override tables: it is part of
//! `definition_hash`, not of `core_hash`, and the adapters render it
//! themselves (Codex: [`crate::mcp::adapter::codex::policy::neutral_overrides`]).
//!
//! Validation, in check order (each step has its own rule code):
//!
//! 1. shape: a non-empty section, a valid `limit_to`, a non-empty `tools`
//!    table, and only `allow`, `ask` or `deny` as values;
//! 2. tool names (`crate::mcp::adapter::codex::policy`): at most `MAX_TOOL_NAME`
//!    characters, then `is_accepted_tool_name` (including its secret-shape
//!    rule), in sorted order; a rejected name is never shown, the field is
//!    `tool_policy.tools`;
//! 3. only when the policy reaches Claude Code ([`ToolPolicy::reaches`],
//!    decided by `limit_to` alone, never by the current selection or
//!    targets): the full name `mcp__<server>__<tool>` is at most
//!    [`MAX_CLAUDE_FULL_NAME`] characters, no two names map to one Claude Code
//!    rule ([`claude_tool_name`]), and no `allow` names a tool that Claude Code
//!    rewrites. Codex matches raw tool names, so under `limit_to = ["codex"]`
//!    two names never collide and only the Codex limits apply;
//! 4. strict exclusion: no native Codex policy key next to the section.

use std::collections::{BTreeMap, BTreeSet};

use crate::mcp::config::Harness;

/// The longest full Claude Code tool name, `mcp__<server>__<tool>`: Claude
/// Code leaves a longer tool out of the tool list it sends to the model.
pub const MAX_CLAUDE_FULL_NAME: usize = 128;

/// The native Codex override keys a definition with `tool_policy` must not
/// carry (strict exclusion). `approval_policy` conflicts only as `"local"`.
pub const EXCLUDED_CODEX_KEYS: &[&str] = &[
    "tools",
    "default_tools_approval_mode",
    "enabled_tools",
    "disabled_tools",
];

/// The permission of one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    /// The tool runs without asking.
    Allow,
    /// The harness asks before every call.
    Ask,
    /// The tool is never called.
    Deny,
}

impl Permission {
    /// Every permission, in declaration order.
    pub const ALL: &'static [Permission] = &[Permission::Allow, Permission::Ask, Permission::Deny];

    /// The stable string form, as written in a definition.
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::Allow => "allow",
            Permission::Ask => "ask",
            Permission::Deny => "deny",
        }
    }

    /// Parses the stable string form; exact and case-sensitive.
    pub fn from_code(text: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|permission| permission.as_str() == text)
    }
}

/// A validated neutral tool policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPolicy {
    /// `limit_to`: the harnesses the policy reaches; `None` when absent,
    /// which means every harness the server is synced to. Never empty.
    pub limit_to: Option<BTreeSet<Harness>>,
    /// The permission per exact protocol tool name, sorted by name. Never
    /// empty; every name passes `is_accepted_tool_name`.
    pub tools: BTreeMap<String, Permission>,
}

impl ToolPolicy {
    /// Whether the policy reaches `harness`: `limit_to` is absent or lists
    /// it. This depends on the definition only, never on a selection.
    pub fn reaches(&self, harness: Harness) -> bool {
        self.limit_to
            .as_ref()
            .is_none_or(|harnesses| harnesses.contains(&harness))
    }
}

/// Parses a `limit_to` entry.
pub fn harness_of(text: &str) -> Option<Harness> {
    Harness::ALL
        .iter()
        .copied()
        .find(|harness| harness.as_str() == text)
}

/// A tool name as Claude Code normalizes it: every character outside
/// `[A-Za-z0-9_-]` becomes `_`, one for one. For an
/// accepted name (`is_accepted_tool_name`) only `.` changes, and the
/// length stays the same.
pub fn claude_tool_name(tool: &str) -> String {
    tool.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The full Claude Code rule name `mcp__<server>__<tool>` of a tool, with
/// the tool name normalized ([`claude_tool_name`]); a valid server name
/// needs no normalization.
pub fn claude_rule_name(server: &str, tool: &str) -> String {
    format!("mcp__{server}__{}", claude_tool_name(tool))
}

/// A `note` of a policy on one harness's entry: the field
/// (`tool_policy.tools.<tool>`) and the reason. Tool names are accepted
/// names, so they may be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyNote {
    /// The field, `tool_policy.tools.<tool>`.
    pub field: String,
    /// The reason.
    pub reason: String,
}

/// The `note`s of `policy` on the entry of `server` for `harness` (ADR
/// 0009, "Refusals, collisions and conflicts"; sync, `sync --dry-run` and
/// the approval views report them):
///
/// - for a harness excluded by `limit_to`, one per rule (a `deny`
///   included): the rule is not applied there, and the entry is still
///   written;
/// - on Claude Code, one per `deny` or `ask` for a name with `.`: Claude
///   Code normalizes the name, so the rule also matches a tool with the
///   normalized name. An `allow` for such a name is rejected by validation,
///   and a name with `_` gets no note (a documented limitation).
pub fn policy_notes(server: &str, policy: &ToolPolicy, harness: Harness) -> Vec<PolicyNote> {
    let field =
        |tool: &str| crate::mcp::adapter::codex::policy::tool_field("tool_policy.", tool, None);
    let client = match harness {
        Harness::Claude => "Claude Code",
        Harness::Codex => "Codex",
        Harness::Antigravity => "Google Antigravity",
    };
    if !policy.reaches(harness) {
        let fallback = match harness {
            Harness::Claude => "Claude Code's own permission settings govern the tool",
            Harness::Codex => "the server default mode or the tool annotations govern the tool",
            Harness::Antigravity => "Antigravity's own permission settings govern the tool",
        };
        return policy
            .tools
            .iter()
            .map(|(tool, permission)| PolicyNote {
                field: field(tool),
                reason: format!(
                    "the `{}` rule is not applied in {client}: `tool_policy.limit_to` excludes \
                     it; {fallback}",
                    permission.as_str()
                ),
            })
            .collect();
    }
    if harness != Harness::Claude {
        return Vec::new();
    }
    policy
        .tools
        .iter()
        .filter(|(tool, permission)| tool.contains('.') && **permission != Permission::Allow)
        .map(|(tool, permission)| {
            let normalized = claude_tool_name(tool);
            PolicyNote {
                field: field(tool),
                reason: format!(
                    "Claude Code normalizes the tool name `{tool}` to `{normalized}`: the `{}` \
                     rule `{}` also matches a tool named `{normalized}`",
                    permission.as_str(),
                    claude_rule_name(server, tool)
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The length of [`claude_rule_name`], in characters.
    fn claude_full_name_len(server: &str, tool: &str) -> usize {
        claude_rule_name(server, tool).chars().count()
    }

    #[test]
    fn permissions_should_round_trip() {
        for permission in Permission::ALL {
            assert_eq!(
                Permission::from_code(permission.as_str()),
                Some(*permission)
            );
        }
        assert_eq!(Permission::from_code("Allow"), None);
        assert_eq!(Permission::from_code("approve"), None);
    }

    #[test]
    fn reach_should_follow_limit_to_only() {
        let tools = BTreeMap::from([("read".to_owned(), Permission::Allow)]);
        let all = ToolPolicy {
            limit_to: None,
            tools: tools.clone(),
        };
        assert!(all.reaches(Harness::Codex) && all.reaches(Harness::Claude));
        let codex = ToolPolicy {
            limit_to: Some(BTreeSet::from([Harness::Codex])),
            tools,
        };
        assert!(codex.reaches(Harness::Codex));
        assert!(!codex.reaches(Harness::Claude));
        assert_eq!(harness_of("claude"), Some(Harness::Claude));
        assert_eq!(harness_of("all"), None);
    }

    #[test]
    fn claude_normalization_should_rewrite_dots_only_for_accepted_names() {
        assert_eq!(claude_tool_name("get.user"), "get_user");
        assert_eq!(claude_tool_name("Get-User_2"), "Get-User_2");
        assert_eq!(claude_tool_name("a b/c"), "a_b_c");
        assert_eq!(claude_rule_name("gh", "get.user"), "mcp__gh__get_user");
        assert_eq!(claude_full_name_len("s", "a.b"), "mcp__s__a_b".len());
    }

    use crate::mcp::definition::{DefinitionError, parse_definition};
    use crate::mcp::rule::Rule;

    fn text(server: &str, rest: &str) -> String {
        format!("name = \"{server}\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n{rest}")
    }

    /// The policy of a valid definition.
    fn accepted(server: &str, rest: &str) -> ToolPolicy {
        parse_definition(&text(server, rest), server)
            .unwrap_or_else(|error| panic!("{rest}: {error}"))
            .tool_policy
            .expect("a policy")
    }

    /// The error of the runtime parser.
    fn rejected(server: &str, rest: &str) -> DefinitionError {
        parse_definition(&text(server, rest), server).unwrap_err()
    }

    fn assert_rule(server: &str, rest: &str, rule: Rule, field: &str) {
        let error = rejected(server, rest);
        assert_eq!((error.rule, error.field.as_str()), (rule, field), "{rest}");
    }

    const EXAMPLE: &str = "[tool_policy]\nlimit_to = [\"codex\", \"claude\"]\n\
                           [tool_policy.tools]\nread_file = \"allow\"\n\
                           write_file = \"ask\"\ndelete_repo = \"deny\"\n";

    #[test]
    fn tool_policy_should_accept_the_example() {
        let policy = accepted("gh", EXAMPLE);
        assert_eq!(
            policy.limit_to,
            Some(BTreeSet::from([Harness::Claude, Harness::Codex]))
        );
        assert_eq!(
            policy.tools,
            BTreeMap::from([
                ("delete_repo".to_owned(), Permission::Deny),
                ("read_file".to_owned(), Permission::Allow),
                ("write_file".to_owned(), Permission::Ask),
            ])
        );
        // Without the section nothing changes.
        let plain = parse_definition(&text("gh", ""), "gh").unwrap();
        assert_eq!(plain.tool_policy, None);
    }

    #[test]
    fn tool_policy_should_enforce_shape_rules() {
        let cases: &[(&str, Rule, &str)] = &[
            ("[tool_policy]\n", Rule::ToolPolicyEmpty, "tool_policy"),
            (
                "[tool_policy]\nlimit_to = [\"codex\"]\n",
                Rule::ToolPolicyEmpty,
                "tool_policy",
            ),
            (
                "[tool_policy]\ntools = {}\n",
                Rule::ToolPolicyEmpty,
                "tool_policy.tools",
            ),
            (
                "[tool_policy]\ntools = [\"read\"]\n",
                Rule::WrongType,
                "tool_policy.tools",
            ),
            (
                "[tool_policy]\nharnesses = [\"codex\"]\n[tool_policy.tools]\nread = \"allow\"\n",
                Rule::UnknownKey,
                "tool_policy.harnesses",
            ),
            (
                "[tool_policy]\nlimit_to = []\n[tool_policy.tools]\nread = \"allow\"\n",
                Rule::ToolPolicyLimitToInvalid,
                "tool_policy.limit_to",
            ),
            (
                "[tool_policy]\nlimit_to = \"codex\"\n[tool_policy.tools]\nread = \"allow\"\n",
                Rule::WrongType,
                "tool_policy.limit_to",
            ),
            (
                "[tool_policy]\nlimit_to = [\"codex\", \"CANARY\"]\n[tool_policy.tools]\nread = \"allow\"\n",
                Rule::ToolPolicyLimitToInvalid,
                "tool_policy.limit_to[1]",
            ),
            (
                "[tool_policy]\nlimit_to = [\"all\"]\n[tool_policy.tools]\nread = \"allow\"\n",
                Rule::ToolPolicyLimitToInvalid,
                "tool_policy.limit_to[0]",
            ),
            (
                "[tool_policy]\nlimit_to = [\"codex\", \"codex\"]\n[tool_policy.tools]\nread = \"allow\"\n",
                Rule::ToolPolicyLimitToInvalid,
                "tool_policy.limit_to[1]",
            ),
            (
                "[tool_policy]\nlimit_to = [1]\n[tool_policy.tools]\nread = \"allow\"\n",
                Rule::ToolPolicyLimitToInvalid,
                "tool_policy.limit_to[0]",
            ),
            (
                "[tool_policy.tools]\nread = \"approve\"\n",
                Rule::ToolPolicyValueInvalid,
                "tool_policy.tools.read",
            ),
            (
                "[tool_policy.tools]\nread = \"Allow\"\n",
                Rule::ToolPolicyValueInvalid,
                "tool_policy.tools.read",
            ),
            (
                "[tool_policy.tools]\nread = true\n",
                Rule::ToolPolicyValueInvalid,
                "tool_policy.tools.read",
            ),
            (
                "[tool_policy.tools.read]\nmode = \"allow\"\n",
                Rule::ToolPolicyValueInvalid,
                "tool_policy.tools.read",
            ),
            (
                "[tool_policy.tools]\n\"ghp_CANARYabcdefghijklmnopqrstuvwxyz0123\" = \"never\"\n",
                Rule::ToolPolicyValueInvalid,
                "tool_policy.tools",
            ),
        ];
        for (rest, rule, field) in cases {
            assert_rule("gh", rest, *rule, field);
            assert!(!format!("{:?}", rejected("gh", rest)).contains("CANARY"));
        }
        let scalar = parse_definition(
            "name = \"gh\"\ntool_policy = 1\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n",
            "gh",
        )
        .unwrap_err();
        assert_eq!(
            (scalar.rule, scalar.field.as_str()),
            (Rule::WrongType, "tool_policy")
        );
    }

    #[test]
    fn rejected_should_name_are_never_shown() {
        for name in [
            "CANARY tool",
            "CANARY/tool",
            "ghp_CANARYabcdefghijklmnopqrstuvwxyz0123",
            "",
            "CANARY\u{e4}",
        ] {
            for limit in ["", "limit_to = [\"codex\"]\n"] {
                let rest =
                    format!("[tool_policy]\n{limit}[tool_policy.tools]\n\"{name}\" = \"deny\"\n");
                let error = rejected("gh", &rest);
                assert_eq!(error.rule, Rule::ToolPolicyToolNameInvalid, "{rest}");
                assert_eq!(error.field, "tool_policy.tools");
                let shown = format!("{error:?} {error}");
                assert!(!shown.contains("CANARY"), "{shown}");
            }
        }
    }

    #[test]
    fn tool_policy_should_enforce_length_boundaries() {
        let codex = |tool: &str| {
            format!(
                "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\n{tool} = \"allow\"\n"
            )
        };
        let reaching = |tool: &str| format!("[tool_policy.tools]\n{tool} = \"deny\"\n");
        // Codex only: the tool-name limit alone.
        accepted("gh", &codex(&"t".repeat(128)));
        assert_rule(
            "gh",
            &codex(&"t".repeat(129)),
            Rule::ToolPolicyToolNameTooLong,
            "tool_policy.tools",
        );
        // Reaching Claude Code: the full name `mcp__s__<tool>` as well.
        assert_eq!(claude_full_name_len("s", &"t".repeat(120)), 128);
        accepted("s", &reaching(&"t".repeat(120)));
        let full = "t".repeat(121);
        assert_rule(
            "s",
            &reaching(&full),
            Rule::ToolPolicyFullNameTooLong,
            &format!("tool_policy.tools.{full}"),
        );
        // A tool name over its own limit keeps the tool-name code.
        assert_rule(
            "s",
            &reaching(&"t".repeat(129)),
            Rule::ToolPolicyToolNameTooLong,
            "tool_policy.tools",
        );
        // `limit_to = ["claude"]` applies both limits.
        assert_rule(
            "s",
            &format!(
                "[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\n{full} = \"ask\"\n"
            ),
            Rule::ToolPolicyFullNameTooLong,
            &format!("tool_policy.tools.{full}"),
        );
    }

    #[test]
    fn dotted_should_name_and_claude_code_normalization() {
        // Reach is decided by `limit_to`, never by the selection: without it,
        // a dotted `allow` is rejected even for a server synced only to Codex.
        assert_rule(
            "gh",
            "[tool_policy.tools]\n\"get.user\" = \"allow\"\n",
            Rule::ToolPolicyDottedAllow,
            "tool_policy.tools.\"get.user\"",
        );
        assert_rule(
            "gh",
            "[tool_policy]\nlimit_to = [\"claude\", \"codex\"]\n[tool_policy.tools]\n\"get.user\" = \"allow\"\n",
            Rule::ToolPolicyDottedAllow,
            "tool_policy.tools.\"get.user\"",
        );
        assert!(
            Rule::ToolPolicyDottedAllow
                .hint()
                .is_some_and(|hint| hint.contains("limit_to = [\"codex\"]"))
        );
        // `limit_to = ["codex"]` removes the policy from Claude Code.
        let codex = accepted(
            "gh",
            "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\n\"get.user\" = \"allow\"\nget_user = \"deny\"\n",
        );
        assert_eq!(codex.tools.len(), 2);
        // A dotted `deny` or `ask` only tightens: accepted.
        accepted(
            "gh",
            "[tool_policy.tools]\n\"get.user\" = \"deny\"\n\"set.user\" = \"ask\"\n",
        );
        // Two names that map to one Claude Code rule; the later is named.
        assert_rule(
            "gh",
            "[tool_policy.tools]\nget_user = \"deny\"\n\"get.user\" = \"deny\"\n",
            Rule::ToolPolicyToolNameAmbiguous,
            "tool_policy.tools.get_user",
        );
        assert_rule(
            "gh",
            "[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\n\"a.b\" = \"ask\"\n\"a_b\" = \"allow\"\n",
            Rule::ToolPolicyToolNameAmbiguous,
            "tool_policy.tools.a_b",
        );
        // Ambiguity comes before the dotted `allow`.
        assert_rule(
            "gh",
            "[tool_policy.tools]\n\"a.b\" = \"allow\"\na_b = \"allow\"\n",
            Rule::ToolPolicyToolNameAmbiguous,
            "tool_policy.tools.a_b",
        );
    }

    #[test]
    fn notes_should_cover_excluded_clients_and_dotted_deny_or_ask_only() {
        let both = accepted(
            "gh",
            "[tool_policy.tools]\n\"get.user\" = \"deny\"\n\"set.user\" = \"ask\"\nread = \"allow\"\nget_x = \"deny\"\n",
        );
        let notes = policy_notes("gh", &both, Harness::Claude);
        let fields: Vec<&str> = notes.iter().map(|note| note.field.as_str()).collect();
        assert_eq!(
            fields,
            [
                "tool_policy.tools.\"get.user\"",
                "tool_policy.tools.\"set.user\""
            ]
        );
        assert_eq!(
            notes[0].reason,
            "Claude Code normalizes the tool name `get.user` to `get_user`: the `deny` rule \
             `mcp__gh__get_user` also matches a tool named `get_user`"
        );
        // Codex matches raw names: no note when the policy reaches it.
        assert!(policy_notes("gh", &both, Harness::Codex).is_empty());
        // An excluded client gets one note per rule, a `deny` included.
        let codex_only = accepted(
            "gh",
            "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\nzap = \"deny\"\nread = \"allow\"\n",
        );
        let notes = policy_notes("gh", &codex_only, Harness::Claude);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[1].field, "tool_policy.tools.zap");
        assert!(
            notes[1].reason.starts_with(
                "the `deny` rule is not applied in Claude Code: `tool_policy.limit_to` excludes it"
            ),
            "{}",
            notes[1].reason
        );
        assert!(policy_notes("gh", &codex_only, Harness::Codex).is_empty());
        let claude_only = accepted(
            "gh",
            "[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\nzap = \"deny\"\n",
        );
        let notes = policy_notes("gh", &claude_only, Harness::Codex);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].reason.contains("not applied in Codex"));
    }

    #[test]
    fn claude_rule_details_name_accepted_should_name_and_their_rules() {
        let detail = |server: &str, rest: &str| rejected(server, rest).detail;
        assert_eq!(
            detail("gh", "[tool_policy.tools]\n\"get.user\" = \"allow\"\n").as_deref(),
            Some("tool `get.user` becomes Claude Code rule `mcp__gh__get_user`")
        );
        assert_eq!(
            detail(
                "gh",
                "[tool_policy.tools]\nget_user = \"deny\"\n\"get.user\" = \"ask\"\n"
            )
            .as_deref(),
            Some(
                "tools `get.user` and `get_user` both become Claude Code rule `mcp__gh__get_user`"
            )
        );
        let full = "t".repeat(121);
        assert_eq!(
            detail("s", &format!("[tool_policy.tools]\n{full} = \"deny\"\n")),
            Some(format!(
                "tool `{full}` becomes Claude Code rule `mcp__s__{full}`, 129 characters"
            ))
        );
        let shown = rejected("gh", "[tool_policy.tools]\n\"get.user\" = \"allow\"\n").to_string();
        assert!(
            shown.starts_with(
                "line 6, column 1: field `tool_policy.tools.\"get.user\"` breaks rule \
                 `tool_policy_dotted_allow` (tool `get.user` becomes Claude Code rule \
                 `mcp__gh__get_user`): Claude Code rewrites"
            ),
            "{shown}"
        );
        // Every other rule, rejected names and values included, has none.
        for rest in [
            "[tool_policy.tools]\n\"CANARY tool\" = \"allow\"\n",
            &format!("[tool_policy.tools]\n{} = \"deny\"\n", "t".repeat(129)),
            "[tool_policy.tools]\nread = \"CANARY\"\n",
            "[tool_policy]\nlimit_to = [\"CANARY\"]\n[tool_policy.tools]\nread = \"deny\"\n",
            "[harness.codex]\ndisabled_tools = [\"x\"]\n[tool_policy.tools]\nread = \"allow\"\n",
        ] {
            let error = rejected("gh", rest);
            assert_eq!(error.detail, None, "{rest}");
            assert!(!error.to_string().contains("CANARY"), "{rest}");
        }
        assert_eq!(rejected("gh", "[transport.x]\n").detail, None);
    }

    #[test]
    fn native_codex_policy_keys_should_be_excluded() {
        let policy = "[tool_policy.tools]\nread = \"allow\"\n";
        for (codex, field) in [
            (
                "disabled_tools = [\"zap\"]\n",
                "harness.codex.disabled_tools",
            ),
            ("disabled_tools = []\n", "harness.codex.disabled_tools"),
            (
                "enabled_tools = [\"read\"]\n",
                "harness.codex.enabled_tools",
            ),
            (
                "default_tools_approval_mode = \"prompt\"\n",
                "harness.codex.default_tools_approval_mode",
            ),
            (
                "[harness.codex.tools.read]\napproval_mode = \"approve\"\n",
                "harness.codex.tools",
            ),
            (
                "approval_policy = \"local\"\n",
                "harness.codex.approval_policy",
            ),
            // The first conflicting key in file order.
            (
                "cwd = \"/srv\"\nenabled_tools = [\"a\"]\ndisabled_tools = [\"b\"]\n",
                "harness.codex.enabled_tools",
            ),
        ] {
            let header = if codex.starts_with('[') {
                ""
            } else {
                "[harness.codex]\n"
            };
            assert_rule(
                "gh",
                &format!("{header}{codex}{policy}"),
                Rule::ToolPolicyNativeConflict,
                field,
            );
        }
        // Managed ownership and other Codex keys stay allowed.
        accepted(
            "gh",
            &format!("[harness.codex]\napproval_policy = \"managed\"\ncwd = \"/srv\"\n{policy}"),
        );
        // `limit_to` does not lift the exclusion.
        assert_rule(
            "gh",
            "[harness.codex]\ndisabled_tools = [\"x\"]\n[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\nread = \"allow\"\n",
            Rule::ToolPolicyNativeConflict,
            "harness.codex.disabled_tools",
        );
    }

    #[test]
    fn checks_should_run_in_order_and_the_gate_last() {
        let conflict = "[harness.codex]\ndisabled_tools = [\"x\"]\n";
        // Shape before names.
        assert_rule(
            "gh",
            "[tool_policy.tools]\n\"CANARY tool\" = \"allow\"\nread = \"maybe\"\n",
            Rule::ToolPolicyValueInvalid,
            "tool_policy.tools.read",
        );
        // Names before the Claude Code rules.
        assert_rule(
            "gh",
            "[tool_policy.tools]\n\"a.b\" = \"allow\"\n\"CANARY tool\" = \"deny\"\n",
            Rule::ToolPolicyToolNameInvalid,
            "tool_policy.tools",
        );
        // The Claude Code rules before the exclusion.
        assert_rule(
            "gh",
            &format!("{conflict}[tool_policy.tools]\n\"a.b\" = \"allow\"\n"),
            Rule::ToolPolicyDottedAllow,
            "tool_policy.tools.\"a.b\"",
        );
        // The exclusion before the gate.
        assert_rule(
            "gh",
            &format!("{conflict}[tool_policy.tools]\nread = \"allow\"\n"),
            Rule::ToolPolicyNativeConflict,
            "harness.codex.disabled_tools",
        );
        // A valid policy is accepted.
        for rest in [
            EXAMPLE,
            "[tool_policy.tools]\nread = \"deny\"\n",
            "[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\nread = \"ask\"\n",
        ] {
            accepted("gh", rest);
        }
    }

    #[test]
    fn ambiguity_depends_on_reach_and_values_should_be_never_echoed() {
        let pair = "\"a.b\" = \"ask\"\na_b = \"deny\"\n";
        // Reaching Claude Code, with or without `limit_to`: ambiguous.
        for limit in [
            "",
            "limit_to = [\"claude\"]\n",
            "limit_to = [\"claude\", \"codex\"]\n",
        ] {
            assert_rule(
                "gh",
                &format!("[tool_policy]\n{limit}[tool_policy.tools]\n{pair}"),
                Rule::ToolPolicyToolNameAmbiguous,
                "tool_policy.tools.a_b",
            );
        }
        // Codex matches raw names: no collision under `limit_to = ["codex"]`.
        let policy = accepted(
            "gh",
            &format!("[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\n{pair}"),
        );
        assert_eq!(policy.tools.len(), 2);
        // A rejected value is never echoed, in any rendering of the error.
        for value in ["CANARY", "ghp_CANARYabcdefghijklmnopqrstuvwxyz0123"] {
            let error = rejected("gh", &format!("[tool_policy.tools]\nread = \"{value}\"\n"));
            assert_eq!(error.rule, Rule::ToolPolicyValueInvalid);
            let shown = format!("{error:?} {error}");
            assert!(!shown.contains("CANARY"), "{shown}");
        }
        // `limit_to = ["claude"]` alone accepts a name at the full-name limit.
        accepted(
            "s",
            &format!(
                "[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\n{} = \"ask\"\n",
                "t".repeat(120)
            ),
        );
    }

    #[test]
    fn adjacent_should_check_report_the_earlier_rule() {
        let long = "t".repeat(129);
        let full = "t".repeat(121);
        let cases: &[(String, Rule)] = &[
            // limit_to before a missing or empty `tools`
            (
                "[tool_policy]\nlimit_to = []\n".to_owned(),
                Rule::ToolPolicyLimitToInvalid,
            ),
            (
                "[tool_policy]\nlimit_to = [\"x\"]\ntools = {}\n".to_owned(),
                Rule::ToolPolicyLimitToInvalid,
            ),
            // limit_to before values
            (
                "[tool_policy]\nlimit_to = [\"x\"]\n[tool_policy.tools]\nread = \"maybe\"\n"
                    .to_owned(),
                Rule::ToolPolicyLimitToInvalid,
            ),
            // values before names
            (
                format!("[tool_policy.tools]\n{long} = \"allow\"\nread = \"maybe\"\n"),
                Rule::ToolPolicyValueInvalid,
            ),
            // names are checked in sorted order, one at a time: the too-long
            // name sorts first here, so its code is reported
            (
                format!("[tool_policy.tools]\n\"z bad\" = \"deny\"\n{long} = \"deny\"\n"),
                Rule::ToolPolicyToolNameTooLong,
            ),
            // names before the full-name limit
            (
                format!("[tool_policy.tools]\n{full} = \"deny\"\n\"bad name\" = \"deny\"\n"),
                Rule::ToolPolicyToolNameInvalid,
            ),
            // full-name-too-long before ambiguity
            (
                format!("[tool_policy.tools]\n{full} = \"deny\"\na_b = \"deny\"\n\"a.b\" = \"deny\"\n"),
                Rule::ToolPolicyFullNameTooLong,
            ),
            // ambiguity before the dotted allow (and before the conflict)
            (
                "[harness.codex]\ndisabled_tools = [\"x\"]\n[tool_policy.tools]\na_b = \"deny\"\n\"a.b\" = \"allow\"\n"
                    .to_owned(),
                Rule::ToolPolicyToolNameAmbiguous,
            ),
        ];
        for (rest, rule) in cases {
            let error = rejected("s", rest);
            assert_eq!(error.rule, *rule, "{rest}");
        }
    }
}
