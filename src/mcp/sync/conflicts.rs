//! Conflicting manual permission rules of a server (ADR 0009, "Refusals,
//! collisions and conflicts"): reported in sync, `sync --dry-run` and the
//! approval preview, never blocking.
//!
//! The settings file the server's rules are read from (the target's user
//! `settings.json`) and the working directory's trusted project settings
//! ([`ProjectRules`]) are tallied through the naming allow-list
//! (`permissions::RuleTally`): only the forms dalo mcp derives for the server
//! leave a read, `mcp__<server>__<tool>` for a tool of its policy (and, in
//! the user settings, of its rule records) and the server-wide
//! `mcp__<server>` and `mcp__<server>__*`. Every other
//! `mcp__<server>__…` element is only counted (`other_rules`).
//!
//! - `contradicting`: a policy rule's identifier in another array; in the
//!   user settings one dalo mcp owns there (a rule moving arrays) is not a
//!   conflict.
//! - `same-rule`: a policy rule in its own array of the project settings.
//!   In the user settings an identical manual rule is the rule-level
//!   `collision` of the plan instead.
//! - `server-wide`: `mcp__<server>` or `mcp__<server>__*` in any array.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::rule_changes::{ConflictKind, RuleConflict, RuleSource};
use crate::mcp::adapter::claude::{
    Presence, ProjectRules, RuleArray, SettingsLocation, read_presence,
};
use crate::mcp::config::Harness;
use crate::mcp::definition::Definition;
use crate::mcp::definition::tool_policy::{Permission, claude_rule_name};
use crate::mcp::state::State;
use crate::mcp::state::rule::RuleKey;
use crate::mcp::store::{Environment, StorePaths};

/// The rules a server's `tool_policy` renders for Claude Code, by rule; empty
/// when it does not reach Claude Code.
pub(super) fn claude_rules(definition: &Definition) -> BTreeMap<String, RuleArray> {
    let Some(policy) = &definition.tool_policy else {
        return BTreeMap::new();
    };
    if !policy.reaches(Harness::Claude) {
        return BTreeMap::new();
    }
    policy
        .tools
        .iter()
        .map(|(tool, permission)| {
            let array = match permission {
                Permission::Allow => RuleArray::Allow,
                Permission::Ask => RuleArray::Ask,
                Permission::Deny => RuleArray::Deny,
            };
            (claude_rule_name(&definition.name, tool), array)
        })
        .collect()
}

/// The conflicts of `name` and the count of its other manual rules: from
/// `presence` (the user settings file at `settings`, `None` when it cannot
/// be read) and `project`. `wanted` is the policy's rendering; `state`
/// holds the rule records.
pub(super) fn conflicts_of(
    name: &str,
    wanted: &BTreeMap<String, RuleArray>,
    state: &State,
    settings: &Path,
    presence: Option<&Presence>,
    project: &ProjectRules,
) -> (Vec<RuleConflict>, usize) {
    let server_wide = [format!("mcp__{name}"), format!("mcp__{name}__*")];
    let project_shown: BTreeSet<String> = wanted
        .keys()
        .cloned()
        .chain(server_wide.iter().cloned())
        .collect();
    let mut user_shown = project_shown.clone();
    user_shown.extend(
        state
            .rules
            .keys()
            .filter(|key| key.server() == name)
            .map(|key| key.rule.clone()),
    );
    let mut conflicts = Vec::new();
    let mut other = 0;
    let mut add = |kind, source, array, rule: String| {
        conflicts.push(RuleConflict {
            kind,
            source,
            array,
            rule,
        });
    };
    if let Some(presence) = presence {
        let tally = presence.tally(name, &user_shown);
        other += tally.other;
        for (array, rule) in tally.found {
            if server_wide.contains(&rule) {
                add(
                    ConflictKind::ServerWide,
                    RuleSource::UserSettings,
                    array,
                    rule,
                );
            } else if wanted.get(&rule).is_some_and(|wanted| *wanted != array) {
                let key = RuleKey {
                    settings: settings.to_path_buf(),
                    array,
                    rule: rule.clone(),
                };
                // A rule dalo mcp owns there is moving arrays.
                if !state.rules.contains_key(&key) {
                    add(
                        ConflictKind::Contradicting,
                        RuleSource::UserSettings,
                        array,
                        rule,
                    );
                }
            }
        }
    }
    let tally = project.tally(name, &project_shown);
    other += tally.other;
    for (array, rule) in tally.found {
        let kind = if server_wide.contains(&rule) {
            ConflictKind::ServerWide
        } else if wanted.get(&rule) == Some(&array) {
            ConflictKind::SameRule
        } else {
            ConflictKind::Contradicting
        };
        add(kind, RuleSource::ProjectSettings, array, rule);
    }
    conflicts.sort_by(|a, b| (a.source, a.array, &a.rule).cmp(&(b.source, b.array, &b.rule)));
    conflicts.dedup();
    (conflicts, other)
}

/// The conflicts an approval preview shows for a definition whose
/// `tool_policy` reaches Claude Code: against the user settings file of
/// `env` (the default Claude Code target) and the working directory's
/// trusted project settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewConflicts {
    /// The user settings path, as resolved before following a symlink.
    #[serde(serialize_with = "lossy_path")]
    pub settings: PathBuf,
    /// The conflicting manual rules, sorted.
    conflicts: Vec<RuleConflict>,
    /// The number of further manual rules for the server not shown.
    pub other_rules: usize,
    /// The refusal code of the user settings file, or `None`; a refused
    /// file is not inspected.
    pub refused: Option<&'static str>,
}

impl PreviewConflicts {
    /// The text lines: one per conflict, the count of rules not shown and a
    /// refusal.
    #[must_use]
    pub fn text(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.conflicts.iter().map(RuleConflict::text).collect();
        if self.other_rules > 0 {
            lines.push(format!(
                "permission rules: {} other rule(s) for this server not shown",
                self.other_rules
            ));
        }
        if let Some(code) = self.refused {
            lines.push(format!(
                "permission rules: {} refused ({code}); its rules are not checked for conflicts",
                self.settings.to_string_lossy()
            ));
        }
        lines
    }

    /// Whether the preview shows nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.conflicts.is_empty() && self.other_rules == 0 && self.refused.is_none()
    }
}

/// The [`PreviewConflicts`] of `definition`; `None` when its `tool_policy`
/// does not reach Claude Code or the user settings location is unknown.
/// Read-only.
#[must_use]
pub fn preview_conflicts(
    paths: &StorePaths,
    env: &Environment,
    definition: &Definition,
) -> Option<PreviewConflicts> {
    let wanted = claude_rules(definition);
    if wanted.is_empty() {
        return None;
    }
    let location = SettingsLocation::resolve(env).ok()?;
    let state = crate::mcp::state::load(paths).unwrap_or_default();
    let (presence, refused) = match read_presence(&location) {
        Ok(presence) => (Some(presence), None),
        Err(crate::mcp::adapter::claude::PermissionsError::Refused(refusal)) => {
            (None, Some(refusal.code()))
        }
        Err(_) => (None, None),
    };
    let (conflicts, other_rules) = conflicts_of(
        &definition.name,
        &wanted,
        &state,
        location.file(),
        presence.as_ref(),
        &ProjectRules::read(env),
    );
    Some(PreviewConflicts {
        settings: location.file().to_path_buf(),
        conflicts,
        other_rules,
        refused,
    })
}

fn lossy_path<S: serde::Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}
