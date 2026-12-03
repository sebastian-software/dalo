//! The policy the rollback guard compares ([`super::Approvals::rollback_drops`]):
//! one effective per-client policy of a definition, built from its neutral
//! form (`tool_policy`, per `limit_to`) and its native Codex form
//! (`default_tools_approval_mode`, `tools.<tool>.approval_mode`,
//! `enabled_tools` and `disabled_tools`), d-mcp ADR 0009 "Rollback guard".
//!
//! Per client (Codex and Claude Code) every tool gets one [`Grant`]:
//!
//! - Codex: `deny` when it is listed in `disabled_tools` (a neutral `deny`
//!   or the native key), or when a native `enabled_tools` does not list it
//!   (an `enabled_tools` counts as a `deny` of every tool it does not
//!   list); otherwise `allow` when its effective approval mode is `approve`
//!   (a neutral `allow` renders `approve`); otherwise neither.
//! - Claude Code: the neutral `allow` and `deny` of a policy that reaches
//!   it; every other tool falls back to Claude Code's own prompting.
//!
//! Every tool the policies do not name shares one grant (the server default,
//! or the `deny` of an `enabled_tools`), compared like a named tool.
//!
//! An earlier hash is dropped as `broader-approve` when it grants `allow` to
//! a tool, on either client, that the new hash does not, and as `lost-deny`
//! when the new hash denies a tool, on either client, that it does not deny.
//! Both are compared only when the new hash *uses denies*: it has
//! `tool_policy`, a non-empty native `disabled_tools` or a native
//! `enabled_tools`. Otherwise the Codex side
//! is the mode comparison the guard always made
//! ([`ApprovalPolicy::grants_approve_beyond`]), so approval behavior is
//! unchanged without these keys. The `approves_every_tool` shortcut
//! (`GuardPolicy::skips_guard`) applies only then, and only to the Codex
//! side: an earlier hash whose neutral `allow` reaches Claude Code beyond
//! the new hash is still dropped, and an earlier hash that cannot be
//! resolved is always dropped (fail closed: it could carry such an `allow`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use super::DropReason;
use crate::mcp::adapter::codex::policy::{
    self, ApprovalMode, ApprovalPolicy, DISABLED_TOOLS_KEY, neutral_overrides,
};
use crate::mcp::config::Harness;
use crate::mcp::definition::{Definition, Permission};

/// The native Codex key of the tool allow-list.
const ENABLED_TOOLS_KEY: &str = "enabled_tools";

/// What a client grants one tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Grant {
    /// The tool is never called.
    Deny,
    /// The client asks, or decides from the tool's annotations.
    #[default]
    Other,
    /// The tool runs without asking (`allow`, Codex `approve`).
    Allow,
}

/// The grants of one client.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ClientPolicy {
    /// The grant of every tool not in `tools`.
    rest: Grant,
    /// The grants of the named tools.
    tools: BTreeMap<String, Grant>,
}

impl ClientPolicy {
    fn grant(&self, tool: Option<&str>) -> Grant {
        tool.and_then(|tool| self.tools.get(tool))
            .copied()
            .unwrap_or(self.rest)
    }

    /// Whether `self` (earlier) grants `allow` beyond `new`, and whether
    /// it lacks a `deny` of `new`; compared for every named tool and the
    /// rest.
    fn compare(&self, new: &ClientPolicy) -> (bool, bool) {
        let tools: BTreeSet<&str> = self
            .tools
            .keys()
            .chain(new.tools.keys())
            .map(String::as_str)
            .collect();
        let mut broader = false;
        let mut lost = false;
        for tool in std::iter::once(None).chain(tools.into_iter().map(Some)) {
            let (old, new) = (self.grant(tool), new.grant(tool));
            broader |= old == Grant::Allow && new != Grant::Allow;
            lost |= new == Grant::Deny && old != Grant::Deny;
        }
        (broader, lost)
    }
}

/// The effective per-client policy of a definition, as the rollback guard
/// compares it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuardPolicy {
    /// The Codex approval modes (from `tool_policy` or the native keys).
    modes: ApprovalPolicy,
    codex: ClientPolicy,
    claude: ClientPolicy,
    /// `tool_policy`, a non-empty native `disabled_tools` or a native
    /// `enabled_tools`.
    uses_denies: bool,
    /// The tools a neutral `allow` grants, with the clients it reaches.
    neutral_allows: BTreeMap<String, BTreeSet<Harness>>,
}

/// The string items of a native list key: `Ok(None)` when absent, `Err`
/// when it is not an array of strings.
fn list(table: Option<&Map<String, Value>>, key: &str) -> Result<Option<Vec<String>>, ()> {
    let Some(value) = table.and_then(|table| table.get(key)) else {
        return Ok(None);
    };
    value
        .as_array()
        .ok_or(())?
        .iter()
        .map(|item| item.as_str().map(str::to_owned).ok_or(()))
        .collect::<Result<Vec<_>, ()>>()
        .map(Some)
}

/// The Codex grants of `modes`, `disabled_tools` and `enabled_tools`.
fn codex_client(
    modes: &ApprovalPolicy,
    disabled: &[String],
    enabled: Option<&[String]>,
) -> ClientPolicy {
    let grant = |tool: Option<&str>| {
        let denied = match tool {
            Some(tool) => {
                disabled.iter().any(|name| name == tool)
                    || enabled.is_some_and(|enabled| !enabled.iter().any(|name| name == tool))
            }
            None => enabled.is_some(),
        };
        let approve = match tool {
            Some(tool) => modes.effective_mode(tool) == ApprovalMode::Approve,
            None => modes.default_mode == Some(ApprovalMode::Approve),
        };
        if denied {
            Grant::Deny
        } else if approve {
            Grant::Allow
        } else {
            Grant::Other
        }
    };
    let names: BTreeSet<&str> = modes
        .tools
        .keys()
        .map(String::as_str)
        .chain(disabled.iter().map(String::as_str))
        .chain(enabled.into_iter().flatten().map(String::as_str))
        .collect();
    ClientPolicy {
        rest: grant(None),
        tools: names
            .into_iter()
            .map(|tool| (tool.to_owned(), grant(Some(tool))))
            .collect(),
    }
}

impl GuardPolicy {
    /// The policy of `definition` from its valid parts: an invalid approval
    /// mode or tool name is left out, a native list that is not an array of
    /// strings counts as absent.
    #[must_use]
    pub fn of(definition: &Definition) -> Self {
        Self::build(definition).0
    }

    /// The policy of an earlier definition; `None` when a policy part is
    /// invalid, so the guard drops its hash as `unresolved` (fail safe).
    #[must_use]
    pub fn resolved(definition: &Definition) -> Option<Self> {
        let (policy, complete) = Self::build(definition);
        complete.then_some(policy)
    }

    fn build(definition: &Definition) -> (Self, bool) {
        let native = definition.overrides.get(Harness::Codex.as_str());
        let mut complete = true;
        let mut guard = GuardPolicy::default();
        let (disabled, enabled) = match &definition.tool_policy {
            Some(neutral) => {
                guard.uses_denies = true;
                let rendered = neutral_overrides(neutral);
                let check = policy::check_definition(Some(&rendered));
                complete &= check.problems.is_empty();
                guard.modes = check.policy;
                let reach: BTreeSet<Harness> = Harness::ALL
                    .iter()
                    .copied()
                    .filter(|harness| neutral.reaches(*harness))
                    .collect();
                if neutral.reaches(Harness::Claude) {
                    for (tool, permission) in &neutral.tools {
                        let grant = match permission {
                            Permission::Allow => Grant::Allow,
                            Permission::Ask => Grant::Other,
                            Permission::Deny => Grant::Deny,
                        };
                        guard.claude.tools.insert(tool.clone(), grant);
                    }
                }
                for (tool, permission) in &neutral.tools {
                    if *permission == Permission::Allow {
                        guard.neutral_allows.insert(tool.clone(), reach.clone());
                    }
                }
                let disabled = list(Some(&rendered), DISABLED_TOOLS_KEY).unwrap_or_default();
                (disabled.unwrap_or_default(), None)
            }
            None => {
                let check = policy::check_definition(native);
                complete &= check.problems.is_empty();
                guard.modes = check.policy;
                let disabled = list(native, DISABLED_TOOLS_KEY).unwrap_or_else(|()| {
                    complete = false;
                    None
                });
                let enabled = list(native, ENABLED_TOOLS_KEY).unwrap_or_else(|()| {
                    complete = false;
                    None
                });
                let disabled = disabled.unwrap_or_default();
                guard.uses_denies = !disabled.is_empty() || enabled.is_some();
                (disabled, enabled)
            }
        };
        guard.codex = codex_client(&guard.modes, &disabled, enabled.as_deref());
        (guard, complete)
    }

    /// A policy of Codex approval modes only, as the guard of a definition
    /// without denies sees it.
    #[cfg(test)]
    pub(crate) fn from_modes(modes: ApprovalPolicy) -> Self {
        let codex = codex_client(&modes, &[], None);
        GuardPolicy {
            modes,
            codex,
            ..GuardPolicy::default()
        }
    }

    /// Whether the definition has `tool_policy`, a non-empty native
    /// `disabled_tools` or a native `enabled_tools`: only then does the
    /// guard compare Codex denies, and only then is the
    /// `approves_every_tool` shortcut bypassed.
    #[cfg(test)]
    #[must_use]
    pub fn uses_denies(&self) -> bool {
        self.uses_denies
    }

    /// Whether approving this policy needs no Codex guard: Codex calls
    /// every tool with `approve` and the policy uses no deny, so no earlier
    /// hash can be broader on Codex. The Claude Code side is still compared
    /// ([`Self::drop_reason`]), and an earlier hash that cannot be resolved
    /// is still dropped ([`super::Approvals::rollback_drops`]).
    #[cfg(test)]
    #[must_use]
    pub fn skips_guard(&self) -> bool {
        !self.uses_denies && self.modes.approves_every_tool()
    }

    /// Whether a neutral `allow` is part of the policy.
    #[cfg(test)]
    #[must_use]
    pub fn has_neutral_allow(&self) -> bool {
        !self.neutral_allows.is_empty()
    }

    /// Why the guard drops this earlier policy when `new` is approved, or
    /// `None` when it keeps it: `broader-approve` before `lost-deny`.
    #[must_use]
    pub fn drop_reason(&self, new: &GuardPolicy) -> Option<DropReason> {
        let (codex_broader, codex_lost) = if new.uses_denies {
            self.codex.compare(&new.codex)
        } else {
            (self.modes.grants_approve_beyond(&new.modes), false)
        };
        let (claude_broader, claude_lost) = self.claude.compare(&new.claude);
        if codex_broader || claude_broader {
            Some(DropReason::BroaderApprove)
        } else if codex_lost || claude_lost {
            Some(DropReason::LostDeny)
        } else {
            None
        }
    }

    /// The tools a neutral `allow` of this policy grants on a client where
    /// none of the `earlier` policies grants `allow` (Codex `approve`)
    /// already, sorted. Without an earlier policy every neutral `allow` is
    /// new.
    #[must_use]
    pub fn new_allows<'a>(
        &self,
        earlier: impl IntoIterator<Item = &'a GuardPolicy>,
    ) -> Vec<String> {
        let earlier: Vec<&GuardPolicy> = earlier.into_iter().collect();
        self.neutral_allows
            .iter()
            .filter(|(tool, clients)| {
                clients.iter().any(|client| {
                    !earlier.iter().any(|old| {
                        let side = match client {
                            Harness::Codex => &old.codex,
                            Harness::Claude => &old.claude,
                        };
                        side.grant(Some(tool)) == Grant::Allow
                    })
                })
            })
            .map(|(tool, _)| tool.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::definition::parse_definition;

    fn definition(tail: &str) -> Definition {
        let text = format!(
            "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"/usr/bin/web\"\n{tail}"
        );
        parse_definition(&text, "web").unwrap()
    }

    fn neutral(tools: &str) -> GuardPolicy {
        GuardPolicy::of(&definition(&format!("[tool_policy.tools]\n{tools}")))
    }

    fn native(codex: &str) -> GuardPolicy {
        GuardPolicy::of(&definition(&format!("[harness.codex]\n{codex}")))
    }

    #[test]
    fn a_new_native_deny_drops_an_older_policy_without_it() {
        let old = neutral("x = \"ask\"\n");
        let new = native("default_tools_approval_mode = \"approve\"\ndisabled_tools = [\"x\"]\n");
        assert!(new.uses_denies() && !new.skips_guard());
        assert_eq!(old.drop_reason(&new), Some(DropReason::LostDeny));
        // The same deny in the older policy keeps it.
        assert_eq!(neutral("x = \"deny\"\n").drop_reason(&new), None);
    }

    #[test]
    fn enabled_tools_deny_every_tool_they_do_not_list() {
        let new = native("enabled_tools = [\"a\"]\n");
        assert!(new.uses_denies());
        // `b` is allowed by the older policy: broader, and its deny is lost.
        let old = neutral("a = \"ask\"\nb = \"allow\"\n");
        assert_eq!(old.drop_reason(&new), Some(DropReason::BroaderApprove));
        // Without an allow, the older policy lacks the deny of every other
        // tool.
        assert_eq!(
            neutral("a = \"ask\"\n").drop_reason(&new),
            Some(DropReason::LostDeny)
        );
        // An older `enabled_tools` that lists no more tools keeps it.
        assert_eq!(native("enabled_tools = [\"a\"]\n").drop_reason(&new), None);
        assert_eq!(
            native("enabled_tools = [\"a\", \"b\"]\n").drop_reason(&new),
            Some(DropReason::LostDeny)
        );
    }

    #[test]
    fn neutral_policies_compare_per_client() {
        let base = neutral("a = \"allow\"\nb = \"ask\"\n");
        // Equal policies are kept.
        assert_eq!(base.drop_reason(&base.clone()), None);
        // The new hash adds a deny.
        let denies = neutral("a = \"allow\"\nb = \"deny\"\n");
        assert_eq!(base.drop_reason(&denies), Some(DropReason::LostDeny));
        // The new hash removes an allow.
        let narrower = neutral("b = \"ask\"\n");
        assert_eq!(
            base.drop_reason(&narrower),
            Some(DropReason::BroaderApprove)
        );
        // A narrower older policy is kept.
        assert_eq!(narrower.drop_reason(&base), None);
        // The same tools limited to Codex: the Claude Code allow is lost.
        let codex_only = GuardPolicy::of(&definition(
            "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\na = \"allow\"\nb = \"ask\"\n",
        ));
        assert_eq!(
            base.drop_reason(&codex_only),
            Some(DropReason::BroaderApprove)
        );
        assert_eq!(codex_only.drop_reason(&base), None);
        // A deny limited to Claude Code is still a deny there.
        let claude_deny = GuardPolicy::of(&definition(
            "[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\nb = \"deny\"\n",
        ));
        assert_eq!(
            neutral("b = \"ask\"\n").drop_reason(&claude_deny),
            Some(DropReason::LostDeny)
        );
    }

    #[test]
    fn without_denies_the_guard_is_the_mode_comparison() {
        let new = native("default_tools_approval_mode = \"prompt\"\n");
        assert!(!new.uses_denies());
        // An older `enabled_tools` still counts its default `approve` as
        // broader, as before.
        let old = native("default_tools_approval_mode = \"approve\"\nenabled_tools = [\"a\"]\n");
        assert_eq!(old.drop_reason(&new), Some(DropReason::BroaderApprove));
        // An older neutral allow reaches Claude Code, where the new hash
        // grants nothing.
        assert_eq!(
            neutral("a = \"allow\"\n").drop_reason(&new),
            Some(DropReason::BroaderApprove)
        );
        assert_eq!(native("disabled_tools = [\"a\"]\n").drop_reason(&new), None);
        assert!(native("default_tools_approval_mode = \"approve\"\n").skips_guard());
        assert!(
            !native("default_tools_approval_mode = \"approve\"\ndisabled_tools = [\"a\"]\n")
                .skips_guard()
        );
        // An empty `disabled_tools` uses no deny.
        assert!(!native("disabled_tools = []\n").uses_denies());
    }

    #[test]
    fn invalid_parts_leave_an_earlier_policy_unresolved() {
        let text = "[harness.codex]\ndefault_tools_approval_mode = \"approve\"\n";
        assert!(GuardPolicy::resolved(&definition(text)).is_some());
        let mut broken = definition(text);
        broken
            .overrides
            .get_mut("codex")
            .unwrap()
            .insert("disabled_tools".to_owned(), Value::from(3));
        assert!(GuardPolicy::resolved(&broken).is_none());
        assert!(!GuardPolicy::of(&broken).uses_denies());
        let mut bad_mode = definition(text);
        bad_mode
            .overrides
            .get_mut("codex")
            .unwrap()
            .insert("default_tools_approval_mode".to_owned(), Value::from("x"));
        assert!(GuardPolicy::resolved(&bad_mode).is_none());
    }

    #[test]
    fn new_allows_compare_per_client() {
        let new = neutral("a = \"allow\"\nb = \"allow\"\nc = \"ask\"\n");
        assert!(new.has_neutral_allow());
        assert_eq!(new.new_allows([]), ["a", "b"]);
        // `a` was allowed on both clients before; `b` only on Codex.
        let old = neutral("a = \"allow\"\n");
        let codex = native("[harness.codex.tools.b]\napproval_mode = \"approve\"\n");
        assert_eq!(new.new_allows([&old, &codex]), ["b"]);
        let both = neutral("a = \"allow\"\nb = \"allow\"\n");
        assert!(new.new_allows([&both]).is_empty());
        assert!(!native("disabled_tools = [\"a\"]\n").has_neutral_allow());
    }
}
