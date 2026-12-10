//! Minimal recovery metadata for ownership release. Native entry values and
//! hashes are deliberately absent. The store lock serializes every transition.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Release {
    pub server: String,
    pub scope: Vec<String>,
    pub steps: Vec<ReleaseStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReleaseStep {
    pub target: Option<String>,
    pub harnesses: Vec<String>,
    pub before: Option<Vec<String>>,
    pub after: Option<Vec<String>>,
    pub local_policy: bool,
    pub rules: Vec<ReleaseRule>,
    pub released: bool,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReleaseRule {
    pub settings: std::path::PathBuf,
    pub array: String,
    pub rule: String,
}

impl Release {
    pub(crate) fn valid(&self) -> bool {
        let sorted_unique = |values: &[String]| values.windows(2).all(|pair| pair[0] < pair[1]);
        let harnesses = |values: &[String]| {
            !values.is_empty()
                && sorted_unique(values)
                && values
                    .iter()
                    .all(|h| matches!(h.as_str(), "antigravity" | "claude" | "codex"))
        };
        let selection = |values: &Option<Vec<String>>| {
            values
                .as_ref()
                .is_none_or(|v| v == &["all"] || harnesses(v))
        };
        crate::mcp::definition::is_valid_name(&self.server)
            && !self.scope.is_empty()
            && sorted_unique(&self.scope)
            && self
                .scope
                .iter()
                .all(|id| crate::mcp::definition::is_valid_name(id))
            && !self.steps.is_empty()
            && self.steps.iter().enumerate().all(|(index, step)| {
                self.steps[..index]
                    .iter()
                    .all(|other| other.target != step.target)
                    && step
                        .target
                        .as_ref()
                        .is_none_or(|id| self.scope.contains(id))
                    && (harnesses(&step.harnesses) || (step.harnesses.is_empty() && step.completed))
                    && selection(&step.before)
                    && selection(&step.after)
                    && (!step.local_policy || step.harnesses.iter().any(|h| h == "codex"))
                    && step.rules.iter().all(|rule| {
                        rule.settings.is_absolute()
                            && matches!(rule.array.as_str(), "allow" | "ask" | "deny")
                            && super::rule::is_valid_rule(&rule.rule)
                            && rule.rule.starts_with(&format!("mcp__{}__", self.server))
                    })
            })
    }
}
