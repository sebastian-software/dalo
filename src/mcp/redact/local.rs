//! Safe, layer-scoped observations of machine-local Codex approval rules.

use serde::Serialize;
use serde_json::Value;

use super::{APPROVE_WARNING, ApprovalPolicyView};
use crate::mcp::adapter::codex::policy::{self, ApprovalMode};

/// An observed exact tool name and its layer-local inheritance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalToolObservation {
    /// A name accepted by the shared native policy validator.
    pub tool: String,
    /// The explicit mode; absent means inheritance.
    pub explicit_mode: Option<ApprovalMode>,
    /// The mode after inheritance within this observed layer only.
    pub layer_mode: ApprovalMode,
    /// `tool`, `server-default`, or `codex-default`.
    pub inherited_from: &'static str,
}

/// A user-layer observation, not a claim about globally effective Codex policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalPolicyObservation {
    /// The observed configuration layer.
    pub scope: String,
    /// These approvals belong to this machine, not the desired definition.
    pub machine_local: bool,
    /// Always false: project layers may contribute additional policy.
    pub globally_effective: bool,
    /// Always false: this mode does not apply policy to Claude Code.
    pub applied_to_claude: bool,
    /// Whether all observed approval settings passed the shared validator.
    pub validated: bool,
    /// Explicit valid modes and safe paths for any rejected parts.
    pub policy: ApprovalPolicyView,
    /// The server mode in this layer, falling back to Codex's `auto`.
    pub layer_default: Option<ApprovalMode>,
    /// The default is inherited from Codex, not written explicitly.
    pub default_inherited: bool,
    /// Exact named tool tables, including valid empty/inheriting tables.
    pub tools: Vec<LocalToolObservation>,
}

impl LocalPolicyObservation {
    /// Observes only validated modes and accepted names; raw tables never escape.
    #[must_use]
    pub fn of(value: &Value, scope: &str) -> Option<Self> {
        let object = value.as_object()?;
        let check = policy::check_native(object);
        let validated = check.problems.is_empty();
        let tools = if validated {
            object
                .get(policy::TOOLS_KEY)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(tool, _)| {
                    let explicit_mode = check.policy.tools.get(tool).copied();
                    LocalToolObservation {
                        tool: tool.clone(),
                        explicit_mode,
                        layer_mode: check.policy.effective_mode(tool),
                        inherited_from: if explicit_mode.is_some() {
                            "tool"
                        } else if check.policy.default_mode.is_some() {
                            "server-default"
                        } else {
                            "codex-default"
                        },
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(Self {
            scope: scope.to_owned(),
            machine_local: true,
            globally_effective: false,
            applied_to_claude: false,
            validated,
            policy: ApprovalPolicyView::from_check(&check),
            layer_default: validated
                .then(|| check.policy.default_mode.unwrap_or(ApprovalMode::Auto)),
            default_inherited: check.policy.default_mode.is_none(),
            tools,
        })
    }

    /// The common disclosure and safe mode summary for every text surface.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = format!(
            "approval ownership=local; managed connection only; observed {}-layer policy is machine-local, not globally effective (project layers may contribute), not shared or applied to Claude Code",
            self.scope
        );
        if let Some(mode) = self.layer_default {
            text.push_str(&format!(
                "; layer default={}{}",
                mode.as_str(),
                if self.default_inherited {
                    " (inherited from Codex auto)"
                } else {
                    " (explicit server default)"
                }
            ));
        }
        for tool in &self.tools {
            text.push_str(&format!(
                "; {}={} ({})",
                policy::tool_field("", &tool.tool, Some(policy::MODE_KEY)),
                tool.layer_mode.as_str(),
                tool.inherited_from
            ));
        }
        if !self.validated {
            text.push_str(
                "; invalid or unsupported policy parts are hidden; connection sync is blocked",
            );
        }
        if self.policy.grants_approve() {
            text.push_str(&format!("; {APPROVE_WARNING}"));
        }
        text
    }
}
