//! Codex tool approval policies: `default_tools_approval_mode` and
//! `tools.<tool>.approval_mode` of an `mcp_servers.<name>` entry, stored in a
//! definition as `harness.codex.default_tools_approval_mode` and
//! `harness.codex.tools.<tool>.approval_mode`.
//!
//! Upstream (Codex 0.165.0 and 0.166.0, `codex-rs/config/src/mcp_types.rs`):
//! a mode is one of `auto` (the default), `prompt`, `writes` or `approve`;
//! a tool table holds `approval_mode` and `output_token_limit`. Codex
//! resolves a tool's mode as `tools[<raw tool name>].approval_mode`, else
//! the server default, else `auto`, so an explicit `auto` differs from an
//! absent mode only where it overrides a server default.
//!
//! This module is the one shared policy validator. [`check_definition`]
//! reads the override table of a definition, [`check_native`] a raw Codex
//! entry; both build the structured [`ApprovalPolicy`] from the parts that
//! pass, independent of any other field of the entry, and report the rest
//! as [`PolicyProblem`]s in a fixed order:
//!
//! 1. tool names ([`is_accepted_tool_name`]), in sorted order;
//! 2. nested keys of the tool tables (only `approval_mode` is managed;
//!    `output_token_limit` is refused as well), in sorted tool order;
//! 3. shapes and modes, server default first, then the tools in sorted
//!    order.
//!
//! A `tools` value that is not a table stops the check of the tools at once.
//! An empty `tools` or `tools.<name>` table is a problem in a definition and
//! a declared normalization of a native entry ([`PolicyCheck::empty`]): it
//! has no effect, as an absent `approval_mode` inherits.
//!
//! No problem ever carries a rejected tool name, an unknown nested key or a
//! value: field paths are built with [`tool_field`], which falls back to the
//! bare `tools` path for a name it would not show.
//!
//! A neutral `[tool_policy]` (d-mcp ADR 0009) is rendered by [`neutral_overrides`]
//! into the native override keys it is equivalent to: `allow` becomes
//! `tools.<tool>.approval_mode = "approve"`, `ask` becomes `"prompt"`, and
//! `deny` lists the tool in `disabled_tools` (sorted, no approval entry).
//! The Codex adapter renders these keys through the same path as a native
//! override, so the output is byte-identical to it. Strict exclusion keeps
//! native policy keys out of such a definition, so nothing is merged. Under
//! a neutral policy, `disabled_tools` is part of the managed policy as well
//! ([`PolicyScope::Neutral`]).

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::mcp::config::Harness;
use crate::mcp::credential::secret_shape_heuristic;
use crate::mcp::definition::{Definition, Permission, ToolPolicy};

/// The key of the server default mode.
pub const DEFAULT_MODE_KEY: &str = "default_tools_approval_mode";
/// The key of the per-tool table.
pub const TOOLS_KEY: &str = "tools";
/// The key of a tool's mode.
pub const MODE_KEY: &str = "approval_mode";
/// The key of the tool deny list; a policy key under a neutral policy only.
pub const DISABLED_TOOLS_KEY: &str = "disabled_tools";
/// The other upstream key of a tool table; dalo mcp does not manage it.
pub const OUTPUT_TOKEN_LIMIT_KEY: &str = "output_token_limit";
/// The longest accepted tool name: the MCP limit for tool names.
pub const MAX_TOOL_NAME: usize = 128;

/// A Codex tool approval mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMode {
    /// Codex decides from the tool's annotations (its default).
    Auto,
    /// Codex always asks.
    Prompt,
    /// Codex asks unless the server marks the tool read-only.
    Writes,
    /// Codex calls the tool without asking.
    Approve,
}

impl ApprovalMode {
    /// Every mode, in the upstream declaration order.
    pub const ALL: &'static [ApprovalMode] = &[
        ApprovalMode::Auto,
        ApprovalMode::Prompt,
        ApprovalMode::Writes,
        ApprovalMode::Approve,
    ];

    /// The stable string form, as Codex writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalMode::Auto => "auto",
            ApprovalMode::Prompt => "prompt",
            ApprovalMode::Writes => "writes",
            ApprovalMode::Approve => "approve",
        }
    }

    /// Parses the stable string form; exact and case-sensitive, as Codex
    /// reads it.
    #[must_use]
    pub fn from_code(text: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|mode| mode.as_str() == text)
    }
}

/// A validated approval policy: only enum-valid modes and accepted tool
/// names. Empty when the entry or definition sets no mode.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApprovalPolicy {
    /// The server default (`default_tools_approval_mode`); `None` when
    /// absent, which Codex reads as `auto`.
    pub default_mode: Option<ApprovalMode>,
    /// The per-tool modes by exact tool name, sorted by name.
    pub tools: BTreeMap<String, ApprovalMode>,
}

impl ApprovalPolicy {
    /// Whether the policy sets no mode at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.default_mode.is_none() && self.tools.is_empty()
    }

    /// Whether the policy grants `approve`, as server default or for a tool.
    #[must_use]
    pub fn grants_approve(&self) -> bool {
        self.default_mode == Some(ApprovalMode::Approve)
            || self
                .tools
                .values()
                .any(|mode| *mode == ApprovalMode::Approve)
    }

    /// The mode Codex applies to `tool`: its own mode, else the server
    /// default, else `auto`.
    #[must_use]
    pub fn effective_mode(&self, tool: &str) -> ApprovalMode {
        self.tools
            .get(tool)
            .copied()
            .or(self.default_mode)
            .unwrap_or(ApprovalMode::Auto)
    }

    /// Whether Codex calls every tool under this policy with `approve`:
    /// the server default and every tool mode are `approve`. No policy can
    /// then grant `approve` beyond it.
    #[cfg(test)]
    #[must_use]
    pub fn approves_every_tool(&self) -> bool {
        self.default_mode == Some(ApprovalMode::Approve)
            && self
                .tools
                .values()
                .all(|mode| *mode == ApprovalMode::Approve)
    }

    /// Whether this policy grants `approve` to a tool that `other` does not:
    /// compared by the effective mode ([`Self::effective_mode`]) of every
    /// tool either policy names, and of every other tool (the server
    /// defaults). A narrower or equal `approve` is not beyond; neither is a
    /// change between the other modes.
    #[must_use]
    pub fn grants_approve_beyond(&self, other: &ApprovalPolicy) -> bool {
        let approve = |policy: &ApprovalPolicy, tool: Option<&str>| match tool {
            Some(tool) => policy.effective_mode(tool) == ApprovalMode::Approve,
            None => policy.default_mode == Some(ApprovalMode::Approve),
        };
        std::iter::once(None)
            .chain(
                self.tools
                    .keys()
                    .chain(other.tools.keys())
                    .map(|tool| Some(tool.as_str())),
            )
            .any(|tool| approve(self, tool) && !approve(other, tool))
    }
}

/// What is wrong with one part of a policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PolicyProblemKind {
    /// A tool name fails [`is_accepted_tool_name`]; it is never shown.
    UnsafeToolName,
    /// A nested key of a tool table other than `approval_mode` and
    /// `output_token_limit`; it is never shown.
    UnknownNestedKey,
    /// `output_token_limit` in a tool table: not managed (refused).
    OutputTokenLimit,
    /// `default_tools_approval_mode` is not a string from the enum.
    InvalidDefaultMode,
    /// `tools` is not a table.
    ToolsNotATable,
    /// `tools.<name>` is not a table.
    ToolNotATable,
    /// `tools.<name>.approval_mode` is not a string from the enum.
    InvalidToolMode,
    /// An empty `tools` table (definitions only).
    EmptyTools,
    /// An empty `tools.<name>` table (definitions only).
    EmptyTool,
}

/// One problem of a policy. Holds an accepted tool name at most.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyProblem {
    /// What is wrong.
    pub kind: PolicyProblemKind,
    /// The tool, for a problem inside an accepted tool's table; `None` for
    /// the top-level keys and for an unsafe tool name.
    pub tool: Option<String>,
}

impl PolicyProblem {
    fn top(kind: PolicyProblemKind) -> Self {
        Self { kind, tool: None }
    }

    fn tool(kind: PolicyProblemKind, name: &str) -> Self {
        Self {
            kind,
            tool: Some(name.to_owned()),
        }
    }

    /// The field path of the problem below `prefix` (`"harness.codex."` for
    /// a definition, `""` for a native entry):
    ///
    /// - an unsafe tool name, a `tools` that is not a table and an empty
    ///   `tools`: `<prefix>tools`;
    /// - an invalid server default: `<prefix>default_tools_approval_mode`;
    /// - `output_token_limit`: `<prefix>tools.<name>.output_token_limit`;
    /// - another nested key, a tool that is not a table and an empty tool:
    ///   `<prefix>tools.<name>` (the key is never echoed);
    /// - an invalid tool mode: `<prefix>tools.<name>.approval_mode`.
    ///
    /// `<name>` goes through [`tool_field`].
    #[must_use]
    pub fn field(&self, prefix: &str) -> String {
        let tool = self.tool.as_deref().unwrap_or_default();
        match self.kind {
            PolicyProblemKind::UnsafeToolName
            | PolicyProblemKind::ToolsNotATable
            | PolicyProblemKind::EmptyTools => format!("{prefix}{TOOLS_KEY}"),
            PolicyProblemKind::InvalidDefaultMode => format!("{prefix}{DEFAULT_MODE_KEY}"),
            PolicyProblemKind::OutputTokenLimit => {
                tool_field(prefix, tool, Some(OUTPUT_TOKEN_LIMIT_KEY))
            }
            PolicyProblemKind::UnknownNestedKey
            | PolicyProblemKind::ToolNotATable
            | PolicyProblemKind::EmptyTool => tool_field(prefix, tool, None),
            PolicyProblemKind::InvalidToolMode => tool_field(prefix, tool, Some(MODE_KEY)),
        }
    }
}

/// The result of a policy check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PolicyCheck {
    /// The parts that pass.
    pub policy: ApprovalPolicy,
    /// Every problem, in check order (see the module docs).
    pub problems: Vec<PolicyProblem>,
    /// Native entries only: the empty tables that have no effect and are
    /// dropped, as field paths without prefix (`tools.<name>` through
    /// [`tool_field`], then `tools` when the table is empty without them),
    /// for tables of accepted names only.
    pub empty: Vec<String>,
}

impl PolicyCheck {
    /// The first problem, as a definition reports exactly one.
    #[must_use]
    pub fn first_problem(&self) -> Option<&PolicyProblem> {
        self.problems.first()
    }
}

/// Whether a tool name may be shown and carried in a policy: 1 to
/// [`MAX_TOOL_NAME`] characters from `[A-Za-z0-9_.-]` that match none of
/// the prefix, JWT and hex secret rules. The entropy rule is not applied,
/// so descriptive names such as `search_documentation_by_keyword_v2` pass.
#[must_use]
pub fn is_accepted_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TOOL_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
        && secret_shape_heuristic(name).is_none()
}

/// A tool name as one segment of a dotted field path: quoted when it
/// contains `.` (`"a.b"`), bare otherwise. Only for accepted names
/// ([`is_accepted_tool_name`]), which hold no character that needs
/// escaping.
#[must_use]
pub fn tool_segment(name: &str) -> Cow<'_, str> {
    if name.contains('.') {
        Cow::Owned(format!("\"{name}\""))
    } else {
        Cow::Borrowed(name)
    }
}

/// The field path of a tool, or of `leaf` inside its table, below `prefix`:
/// `harness.codex.tools."a.b".approval_mode` for prefix `harness.codex.`,
/// tool `a.b` and leaf `approval_mode`. A name that is not accepted
/// ([`is_accepted_tool_name`]) is never shown: the path is then
/// `<prefix>tools`. The one helper for tool paths in validation, import
/// gaps, views, adoption and sync.
#[must_use]
pub fn tool_field(prefix: &str, name: &str, leaf: Option<&str>) -> String {
    if !is_accepted_tool_name(name) {
        return format!("{prefix}{TOOLS_KEY}");
    }
    let mut field = format!("{prefix}{TOOLS_KEY}.{}", tool_segment(name));
    if let Some(leaf) = leaf {
        field.push('.');
        field.push_str(leaf);
    }
    field
}

/// Whether a table of a definition or entry carries a mode, so it has a
/// policy at all: a server default or any tool `approval_mode`, valid or
/// not.
#[must_use]
pub fn carries_mode(table: &Map<String, Value>) -> bool {
    table.contains_key(DEFAULT_MODE_KEY)
        || table
            .get(TOOLS_KEY)
            .and_then(Value::as_object)
            .is_some_and(|tools| {
                tools
                    .values()
                    .any(|tool| tool.as_object().is_some_and(|t| t.contains_key(MODE_KEY)))
            })
}

/// Where a policy is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Definition,
    Native,
}

/// Checks the policy of a definition's `harness.codex` override table.
#[must_use]
pub fn check_definition(overrides: Option<&Map<String, Value>>) -> PolicyCheck {
    overrides.map_or_else(PolicyCheck::default, |table| {
        check(table, Origin::Definition)
    })
}

/// Checks the policy of a raw native Codex entry (an `mcp_servers.<name>`
/// table as JSON). Every other key of the entry is ignored, so the policy
/// is read even when the rest of the entry cannot be imported.
#[must_use]
pub fn check_native(entry: &Map<String, Value>) -> PolicyCheck {
    check(entry, Origin::Native)
}

fn check(table: &Map<String, Value>, origin: Origin) -> PolicyCheck {
    use PolicyProblemKind as Kind;
    let mut result = PolicyCheck::default();
    let tools = match table.get(TOOLS_KEY) {
        None => None,
        Some(Value::Object(tools)) => Some(tools),
        Some(_) => {
            result
                .problems
                .push(PolicyProblem::top(Kind::ToolsNotATable));
            None
        }
    };
    // serde_json's map is sorted by key, so every pass is in sorted order.
    let accepted: Vec<(&String, &Value)> = tools
        .into_iter()
        .flatten()
        .filter(|(name, _)| is_accepted_tool_name(name))
        .collect();
    if tools.is_some_and(|tools| tools.keys().any(|name| !is_accepted_tool_name(name))) {
        result
            .problems
            .push(PolicyProblem::top(Kind::UnsafeToolName));
    }
    for (name, tool) in &accepted {
        let Some(tool) = tool.as_object() else {
            continue;
        };
        if tool.contains_key(OUTPUT_TOKEN_LIMIT_KEY) {
            result
                .problems
                .push(PolicyProblem::tool(Kind::OutputTokenLimit, name));
        }
        if tool
            .keys()
            .any(|key| key != MODE_KEY && key != OUTPUT_TOKEN_LIMIT_KEY)
        {
            result
                .problems
                .push(PolicyProblem::tool(Kind::UnknownNestedKey, name));
        }
    }
    if let Some(default) = table.get(DEFAULT_MODE_KEY) {
        match default.as_str().and_then(ApprovalMode::from_code) {
            Some(mode) => result.policy.default_mode = Some(mode),
            None => result
                .problems
                .push(PolicyProblem::top(Kind::InvalidDefaultMode)),
        }
    }
    if tools.is_some_and(Map::is_empty) {
        match origin {
            Origin::Definition => result.problems.push(PolicyProblem::top(Kind::EmptyTools)),
            Origin::Native => result.empty.push(TOOLS_KEY.to_owned()),
        }
    }
    let mut dropped = 0;
    for (name, tool) in &accepted {
        let Some(tool) = tool.as_object() else {
            result
                .problems
                .push(PolicyProblem::tool(Kind::ToolNotATable, name));
            continue;
        };
        if tool.is_empty() {
            match origin {
                Origin::Definition => result
                    .problems
                    .push(PolicyProblem::tool(Kind::EmptyTool, name)),
                Origin::Native => {
                    result.empty.push(tool_field("", name, None));
                    dropped += 1;
                }
            }
            continue;
        }
        // A table with only refused keys and no mode is reported by pass 2.
        if let Some(mode) = tool.get(MODE_KEY) {
            match mode.as_str().and_then(ApprovalMode::from_code) {
                Some(mode) => {
                    result.policy.tools.insert((*name).clone(), mode);
                }
                None => result
                    .problems
                    .push(PolicyProblem::tool(Kind::InvalidToolMode, name)),
            }
        }
    }
    // A native `tools` table that holds only empty tool tables is empty once
    // they are dropped.
    if origin == Origin::Native && dropped > 0 && tools.is_some_and(|tools| tools.len() == dropped)
    {
        result.empty.push(TOOLS_KEY.to_owned());
    }
    result
}

/// Which native entry keys form the managed Codex policy of a definition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PolicyScope {
    /// A native override policy or none: `default_tools_approval_mode` and
    /// `tools`. `disabled_tools` stays an ordinary override key.
    #[default]
    Native,
    /// A neutral `tool_policy`: also `disabled_tools`, which carries its
    /// `deny` rules.
    Neutral,
}

impl PolicyScope {
    /// The scope of a definition: neutral whenever it has `tool_policy`,
    /// also under `limit_to = ["claude"]`, where strict exclusion keeps every
    /// policy key absent.
    #[must_use]
    pub fn of(definition: &Definition) -> Self {
        if definition.tool_policy.is_some() {
            Self::Neutral
        } else {
            Self::Native
        }
    }

    /// The native entry keys of the policy.
    #[must_use]
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Native => &[DEFAULT_MODE_KEY, TOOLS_KEY],
            Self::Neutral => &[DEFAULT_MODE_KEY, TOOLS_KEY, DISABLED_TOOLS_KEY],
        }
    }
}

/// The native `harness.codex` override keys a neutral policy is equivalent
/// to: `tools` for `allow` (`approve`) and `ask` (`prompt`), sorted by name,
/// and `disabled_tools` for `deny`, sorted, each only when not empty. Empty
/// when the policy does not reach Codex (`limit_to = ["claude"]`), so Codex
/// receives no approval rules.
#[must_use]
pub fn neutral_overrides(policy: &ToolPolicy) -> Map<String, Value> {
    let mut overrides = Map::new();
    if !policy.reaches(Harness::Codex) {
        return overrides;
    }
    let mut tools = Map::new();
    let mut disabled = Vec::new();
    // The policy's map is sorted by name, so both outputs are sorted.
    for (tool, permission) in &policy.tools {
        let mode = match permission {
            Permission::Allow => ApprovalMode::Approve,
            Permission::Ask => ApprovalMode::Prompt,
            Permission::Deny => {
                disabled.push(Value::String(tool.clone()));
                continue;
            }
        };
        let mut table = Map::new();
        table.insert(MODE_KEY.to_owned(), Value::String(mode.as_str().to_owned()));
        tools.insert(tool.clone(), Value::Object(table));
    }
    if !tools.is_empty() {
        overrides.insert(TOOLS_KEY.to_owned(), Value::Object(tools));
    }
    if !disabled.is_empty() {
        overrides.insert(DISABLED_TOOLS_KEY.to_owned(), Value::Array(disabled));
    }
    overrides
}

/// The `harness.codex` override table the Codex adapter renders: the
/// definition's own table plus, under a neutral policy, its
/// [`neutral_overrides`]. Validation keeps native policy keys out of a
/// definition with `tool_policy` (strict exclusion), so the neutral keys
/// never replace a native value. `tool_policy` itself is never merged into
/// [`Definition::overrides`].
#[must_use]
pub fn rendered_overrides(definition: &Definition) -> Option<Cow<'_, Map<String, Value>>> {
    let native = definition.overrides.get(Harness::Codex.as_str());
    let Some(policy) = &definition.tool_policy else {
        return native.map(Cow::Borrowed);
    };
    let mut table = native.cloned().unwrap_or_default();
    for (key, value) in neutral_overrides(policy) {
        // Strict exclusion: validation rejects a native policy key next to
        // `tool_policy`, so the key is never present here. Release builds
        // keep the native value should that invariant ever break.
        debug_assert!(
            !table.contains_key(&key),
            "strict exclusion: native `{key}` next to `tool_policy`"
        );
        table.entry(key).or_insert(value);
    }
    (!table.is_empty()).then_some(Cow::Owned(table))
}

/// The native policy value with every empty `tools.<name>` table, and an
/// empty `tools` table, removed. `None` when nothing of `tools` remains.
#[must_use]
pub fn without_empty_tables(tools: &Value) -> Option<Value> {
    let Value::Object(tools) = tools else {
        return Some(tools.clone());
    };
    let kept: Map<String, Value> = tools
        .iter()
        .filter(|(_, tool)| !tool.as_object().is_some_and(Map::is_empty))
        .map(|(name, tool)| (name.clone(), tool.clone()))
        .collect();
    (!kept.is_empty()).then_some(Value::Object(kept))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn policy(default: Option<ApprovalMode>, tools: &[(&str, ApprovalMode)]) -> ApprovalPolicy {
        ApprovalPolicy {
            default_mode: default,
            tools: tools
                .iter()
                .map(|(tool, mode)| ((*tool).to_owned(), *mode))
                .collect(),
        }
    }

    #[test]
    fn approve_beyond_compares_effective_modes() {
        use ApprovalMode::{Approve, Auto, Prompt, Writes};
        let none = ApprovalPolicy::default();
        let web = policy(None, &[("web", Approve)]);
        let all = policy(Some(Approve), &[]);
        // Adding or broadening `approve` is beyond; narrowing it is not.
        assert!(web.grants_approve_beyond(&none));
        assert!(!none.grants_approve_beyond(&web));
        assert!(all.grants_approve_beyond(&web));
        assert!(!web.grants_approve_beyond(&all));
        // A tool override that leaves the default `approve`.
        assert!(all.grants_approve_beyond(&policy(Some(Approve), &[("web", Prompt)])));
        assert!(!policy(Some(Approve), &[("web", Prompt)]).grants_approve_beyond(&all));
        // `approve` moved to another tool.
        assert!(web.grants_approve_beyond(&policy(None, &[("search", Approve)])));
        // The same `approve`, and changes between the other modes.
        assert!(!web.grants_approve_beyond(&policy(Some(Writes), &[("web", Approve)])));
        assert!(!policy(Some(Prompt), &[("a", Auto)]).grants_approve_beyond(&none));
        assert!(all.approves_every_tool());
        assert!(policy(Some(Approve), &[("web", Approve)]).approves_every_tool());
        assert!(!policy(Some(Approve), &[("web", Auto)]).approves_every_tool());
        assert!(!web.approves_every_tool());
    }

    const LONG: &str = "search_the_complete_product_documentation_and_the_public_knowledge_base_by_keyword_and_return_the_best_matching_docs_sections_v2";

    fn kinds(check: &PolicyCheck) -> Vec<(PolicyProblemKind, String)> {
        check
            .problems
            .iter()
            .map(|problem| (problem.kind, problem.field("harness.codex.")))
            .collect()
    }

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn modes_round_trip() {
        for mode in ApprovalMode::ALL {
            assert_eq!(ApprovalMode::from_code(mode.as_str()), Some(*mode));
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(mode.as_str()));
        }
        assert_eq!(ApprovalMode::from_code("Approve"), None);
        assert_eq!(ApprovalMode::from_code("never"), None);
    }

    #[test]
    fn tool_names_follow_decision_five() {
        assert_eq!(LONG.len(), 128);
        for name in [
            "web_fetch",
            "a.b",
            "search_documentation_by_keyword_v2",
            LONG,
            "x-y",
            "Zq9xK2mWv7pL4nR8tY3bH6cJ1fD5gS0a",
        ] {
            assert!(is_accepted_tool_name(name), "{name}");
        }
        let too_long = format!("{LONG}x");
        for name in [
            "",
            too_long.as_str(),
            "a b",
            "a/b",
            "ä",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig",
            "tool_0123456789abcdef0123456789abcdef",
        ] {
            assert!(!is_accepted_tool_name(name), "{name}");
        }
    }

    #[test]
    fn tool_paths_quote_dotted_names_and_hide_rejected_ones() {
        assert_eq!(
            tool_field("harness.codex.", "a.b", Some(MODE_KEY)),
            "harness.codex.tools.\"a.b\".approval_mode"
        );
        assert_eq!(tool_field("", "web_fetch", None), "tools.web_fetch");
        assert_eq!(tool_field("", "ghp_abcdefghijklmnop", None), "tools");
        assert_eq!(tool_segment("plain"), "plain");
    }

    #[test]
    fn valid_policies_inherit_and_override() {
        let check = check_definition(Some(&object(json!({
            "default_tools_approval_mode": "prompt",
            "tools": {"a.b": {"approval_mode": "approve"}, "web": {"approval_mode": "auto"}},
        }))));
        assert!(check.problems.is_empty(), "{check:?}");
        let policy = &check.policy;
        assert_eq!(policy.default_mode, Some(ApprovalMode::Prompt));
        assert_eq!(policy.effective_mode("a.b"), ApprovalMode::Approve);
        // An explicit `auto` overrides the server default.
        assert_eq!(policy.effective_mode("web"), ApprovalMode::Auto);
        assert_eq!(policy.effective_mode("other"), ApprovalMode::Prompt);
        assert!(policy.grants_approve());
        let tools_only = check_definition(Some(&object(json!({
            "tools": {"web": {"approval_mode": "writes"}},
        }))));
        assert_eq!(
            tools_only.policy.effective_mode("other"),
            ApprovalMode::Auto
        );
        assert!(!tools_only.policy.grants_approve());
        assert!(check_definition(None).policy.is_empty());
        assert!(check_definition(Some(&Map::new())).policy.is_empty());
    }

    #[test]
    fn problems_come_in_the_fixed_order_and_never_echo() {
        let check = check_definition(Some(&object(json!({
            "default_tools_approval_mode": "never",
            "tools": {
                "ghp_abcdefghijklmnopqrstuvwxyz0123456789": {"approval_mode": "approve"},
                "b": {"approval_mode": 1},
                "a": {"approval_mode": "approve", "CANARY_KEY": 1, "output_token_limit": 5},
                "c": "approve",
                "d": {},
            },
        }))));
        assert_eq!(
            kinds(&check),
            [
                (
                    PolicyProblemKind::UnsafeToolName,
                    "harness.codex.tools".to_owned()
                ),
                (
                    PolicyProblemKind::OutputTokenLimit,
                    "harness.codex.tools.a.output_token_limit".to_owned()
                ),
                (
                    PolicyProblemKind::UnknownNestedKey,
                    "harness.codex.tools.a".to_owned()
                ),
                (
                    PolicyProblemKind::InvalidDefaultMode,
                    "harness.codex.default_tools_approval_mode".to_owned()
                ),
                (
                    PolicyProblemKind::InvalidToolMode,
                    "harness.codex.tools.b.approval_mode".to_owned()
                ),
                (
                    PolicyProblemKind::ToolNotATable,
                    "harness.codex.tools.c".to_owned()
                ),
                (
                    PolicyProblemKind::EmptyTool,
                    "harness.codex.tools.d".to_owned()
                ),
            ]
        );
        let text = format!("{check:?}");
        assert!(!text.contains("CANARY") && !text.contains("ghp_"), "{text}");
        // Only the valid parts form the policy.
        assert_eq!(check.policy.tools.len(), 1);
        assert_eq!(check.policy.tools["a"], ApprovalMode::Approve);
        let not_a_table = check_definition(Some(&object(json!({"tools": ["a"]}))));
        assert_eq!(
            kinds(&not_a_table),
            [(
                PolicyProblemKind::ToolsNotATable,
                "harness.codex.tools".to_owned()
            )]
        );
        let empty = check_definition(Some(&object(json!({"tools": {}}))));
        assert_eq!(
            kinds(&empty),
            [(
                PolicyProblemKind::EmptyTools,
                "harness.codex.tools".to_owned()
            )]
        );
    }

    #[test]
    fn native_empty_tables_are_dropped() {
        let check = check_native(&object(json!({
            "command": "x",
            "tools": {"a.b": {}, "web": {"approval_mode": "approve"}},
        })));
        assert!(check.problems.is_empty());
        assert_eq!(check.empty, ["tools.\"a.b\""]);
        let only_empty = check_native(&object(json!({"tools": {"a": {}, "b": {}}})));
        assert_eq!(only_empty.empty, ["tools.a", "tools.b", "tools"]);
        assert_eq!(check_native(&object(json!({"tools": {}}))).empty, ["tools"]);
        assert_eq!(
            without_empty_tables(&json!({"a": {}, "b": {"approval_mode": "auto"}})),
            Some(json!({"b": {"approval_mode": "auto"}}))
        );
        assert_eq!(without_empty_tables(&json!({"a": {}})), None);
        assert_eq!(without_empty_tables(&json!(1)), Some(json!(1)));
    }

    #[test]
    fn carrying_a_mode() {
        assert!(carries_mode(&object(
            json!({"default_tools_approval_mode": "auto"})
        )));
        assert!(carries_mode(&object(
            json!({"tools": {"a": {"approval_mode": "x"}}})
        )));
        assert!(!carries_mode(&object(json!({"tools": {"a": {}}}))));
        assert!(!carries_mode(&object(json!({"tools": {}}))));
        assert!(!carries_mode(&object(json!({"cwd": "/x"}))));
    }
}
