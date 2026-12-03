//! `source add-git` and `source refresh`: rendering of
//! [`git_source::add_git`] and [`refresh::refresh`].
//!
//! The refresh change set carries, for a server changed between two valid
//! definitions, how its Codex tool approval policy changed
//! (`approval_policy_changes`, pin-to-pin: the old pinned snapshot against
//! the new one, not against the last approved definition). The text of
//! every server whose shown (new) view carries a policy containing `approve`
//! adds the `approve` warning, whether or not this commit changed the policy.
//!
//! It also carries the pin-to-pin diff of the neutral `tool_policy`
//! (`tool_policy_changes`, ADR 0009): the tools whose permission was added,
//! removed or changed and a changed `limit_to`, `null` unless either valid
//! definition has `tool_policy` and the two differ. Under a neutral policy
//! `approval_policy_changes` also carries the Codex `disabled_tools` change
//! (`deny_changes`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::mcp::config::LOCAL_SOURCE_ID;
use crate::mcp::definition::Definition;
use crate::mcp::error::{Error, Result};
use crate::mcp::output::{Report, Ui};
use crate::mcp::redact::{
    ApprovalPolicyView, DenyChange, PolicyChange, ToolPolicyChanges, approval_view,
    definition_policy_view, deny_diff, new_allow_warning, policy_diff,
};
use crate::mcp::resolver::{FileEntry, SourceSnapshot};
use crate::mcp::source::git_source::{self, AddGitOptions};
use crate::mcp::source::offered_names;
use crate::mcp::source::refresh::{self, RefreshOptions};
use crate::mcp::store::{Environment, StorePaths};
use crate::mcp::suggest::suggest;

use super::{display, prefix, source_json, source_json_with, user_spec};

/// Runs `source add-git` and renders its report: the source object with
/// the pinned commit, and the names the snapshot offers.
pub(super) fn add_git(
    paths: &StorePaths,
    env: &Environment,
    ui: &mut Ui<'_>,
    options: &AddGitOptions<'_>,
) -> Result<Report> {
    let outcome = git_source::add_git(paths, env, options)?;
    for warning in &outcome.warnings {
        ui.warn(&warning.to_string());
    }
    let id = &outcome.entry.id;
    if !outcome.snapshot.available {
        ui.warn(&format!(
            "source `{id}` has no servers/ directory at commit {}; it is unavailable until one exists",
            outcome.commit.short()
        ));
    }
    let mut offered = offered_names(&outcome.snapshot);
    offered.sort();
    let dry_run = options.dry_run;
    let mut text = format!(
        "{}{} Git source `{id}` (priority {}) at {}: {}",
        prefix(dry_run),
        if dry_run { "added" } else { "Added" },
        outcome.entry.priority,
        outcome.commit.short(),
        options.url,
    );
    text.push_str(&format!(
        "\n  location: {}",
        display(outcome.spec.location())
    ));
    if offered.is_empty() {
        text.push_str("\n  offers no servers");
    } else {
        text.push_str(&format!("\n  offers: {}", offered.join(", ")));
    }
    Ok(Report::new(
        json!({
            "source": source_json_with(&outcome.spec, outcome.snapshot.available),
            "offered": offered,
            "dry_run": dry_run,
        }),
        text,
    ))
}

/// How a definition changed between two snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Added,
    Changed,
    Removed,
}

impl Change {
    fn as_str(self) -> &'static str {
        match self {
            Change::Added => "added",
            Change::Changed => "changed",
            Change::Removed => "removed",
        }
    }
}

/// The files of a snapshot by conflict key.
fn by_key(snapshot: &SourceSnapshot) -> BTreeMap<&str, &FileEntry> {
    snapshot
        .files
        .iter()
        .filter_map(|file| file.key.as_deref().map(|key| (key, file)))
        .collect()
}

/// What identifies a file's content for the change set: the
/// `definition_hash` of a valid definition, or the broken rule. A
/// formatting-only change keeps it.
fn identity(file: &FileEntry) -> (Option<String>, Option<String>) {
    match &file.outcome {
        Ok(definition) => (Some(definition.definition_hash()), None),
        Err(problem) => (None, Some(problem.rule.to_string())),
    }
}

fn valid(file: Option<&FileEntry>) -> Option<&Definition> {
    file.and_then(|file| file.outcome.as_ref().ok())
}

/// How the approval policy changed between two valid definitions: the
/// views, the mode changes and, under a neutral policy, the
/// `disabled_tools` changes; `None` when either side is missing or invalid,
/// or the policy is unchanged.
type PolicyDiff = (
    ApprovalPolicyView,
    ApprovalPolicyView,
    Vec<PolicyChange>,
    Vec<DenyChange>,
);

fn policy_changes(old: Option<&FileEntry>, new: Option<&FileEntry>) -> Option<PolicyDiff> {
    let (old, new) = (valid(old)?, valid(new)?);
    let before = definition_policy_view(old).unwrap_or_default();
    let after = definition_policy_view(new).unwrap_or_default();
    let changes = policy_diff(&before.policy(), &after.policy());
    let denies = deny_diff(&before.disabled_tools, &after.disabled_tools);
    (!changes.is_empty() || !denies.is_empty() || before.hidden != after.hidden)
        .then_some((before, after, changes, denies))
}

/// The pin-to-pin `tool_policy` diff of two valid definitions.
fn tool_policy_changes(
    old: Option<&FileEntry>,
    new: Option<&FileEntry>,
) -> Option<ToolPolicyChanges> {
    ToolPolicyChanges::between(valid(old)?, valid(new)?)
}

/// One entry of the change set, through the approval view.
fn change_json(
    server: &str,
    change: Change,
    old: Option<&FileEntry>,
    new: Option<&FileEntry>,
) -> Value {
    let shown = new.or(old);
    let definition: Option<&Definition> = new.and_then(|file| file.outcome.as_ref().ok());
    let problem = new.and_then(|file| file.outcome.as_ref().err());
    json!({
        "server": server,
        "change": change.as_str(),
        "file": shown.map(|file| file.file.as_str()),
        "definition_hash": definition.map(Definition::definition_hash),
        "previous_hash": old
            .and_then(|file| file.outcome.as_ref().ok())
            .map(Definition::definition_hash),
        "problem": problem.map(|problem| json!({
            "rule": problem.rule,
            "field": problem.field,
            "line": problem.line,
            "column": problem.column,
        })),
        "findings": new.map(|file| &file.findings),
        "approval_policy_changes": policy_changes(old, new).map(|(before, after, changes, denies)| {
            let mut value = json!({
                "before": before,
                "after": after,
                "changes": changes,
            });
            if !denies.is_empty() {
                value["deny_changes"] = json!(denies);
            }
            value
        }),
        "tool_policy_changes": tool_policy_changes(old, new),
        "view": definition.map(approval_view),
        "approval": new.and_then(|file| file.gate),
    })
}

/// Runs `source refresh` and renders the change set between the old and
/// the new pin.
pub(super) fn refresh(
    paths: &StorePaths,
    env: &Environment,
    ui: &mut Ui<'_>,
    options: &RefreshOptions<'_>,
) -> Result<Report> {
    paths.require_initialized()?;
    let config = paths.load_config()?;
    let id = options.id;
    if config
        .source(id)
        .is_some_and(crate::mcp::source::inherited::is_inherited)
    {
        let pins = crate::mcp::lockfile::load(paths)?;
        let spec = crate::mcp::source::source_specs(paths, &config, &pins)
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(crate::mcp::error::Error::InvalidName { what: "source" })?;
        if options.dry_run {
            crate::mcp::source::inherited::validate(paths, &spec, &config)?;
        } else {
            let _lock = crate::mcp::store::StoreLock::acquire(paths)?;
            crate::mcp::source::inherited::publish(paths, &spec)?;
        }
        let provenance = crate::mcp::source::inherited::provenance(&spec);
        return Ok(Report::new(
            json!({"source": super::source_json(&spec), "provenance": provenance, "dry_run": options.dry_run}),
            format!(
                "{}Validated inherited Dalo source `{id}`",
                super::prefix(options.dry_run)
            ),
        ));
    }
    match config.source(id) {
        None if id == LOCAL_SOURCE_ID => {
            return directory_refresh(paths, ui, id, &config, options.dry_run);
        }
        None => {
            let ids = config.sources.iter().map(|source| source.id.as_str());
            return Err(Error::SourceNotFound {
                id: id.to_owned(),
                suggestions: suggest(id, ids.chain([LOCAL_SOURCE_ID])),
            });
        }
        Some(entry) if entry.path().is_some() => {
            return directory_refresh(paths, ui, id, &config, options.dry_run);
        }
        Some(_) => {}
    }
    let outcome = refresh::refresh(paths, env, options)?;
    for warning in &outcome.warnings {
        ui.warn(&warning.to_string());
    }
    if !outcome.new.available {
        ui.warn(&format!(
            "source `{id}` has no servers/ directory at commit {}; it is unavailable until one exists",
            outcome.commit.short()
        ));
    }
    let old = by_key(&outcome.old);
    let new = by_key(&outcome.new);
    let names: BTreeSet<&str> = old.keys().chain(new.keys()).copied().collect();
    let mut changes = Vec::new();
    let mut text_lines = Vec::new();
    for name in names {
        let (before, after) = (old.get(name).copied(), new.get(name).copied());
        let change = match (before, after) {
            (None, Some(_)) => Change::Added,
            (Some(_), None) => Change::Removed,
            (Some(before), Some(after)) if identity(before) != identity(after) => Change::Changed,
            _ => continue,
        };
        let entry = change_json(name, change, before, after);
        let mut line = format!("\n  {} {name}", change.as_str());
        if let Some(hash) = entry["definition_hash"].as_str() {
            line.push_str(&format!(": definition_hash {hash}"));
        }
        if let Some(rule) = entry["problem"]["rule"].as_str() {
            line.push_str(&format!(": invalid (rule `{rule}`)"));
        }
        let view = valid(after).map(approval_view);
        if let Some(view) = &view {
            line.push_str(&format!("\n    view: {}", view.text()));
        }
        if let Some(diff) = tool_policy_changes(before, after) {
            for change in diff.text() {
                line.push_str(&format!("\n    {change}"));
            }
            for tool in diff.new_allows() {
                line.push_str(&format!("\n    {}", new_allow_warning(tool)));
            }
        }
        if let Some((_, after, changes, denies)) = policy_changes(before, after) {
            for change in &changes {
                line.push_str(&format!("\n    approval policy: {}", change.text()));
            }
            for change in &denies {
                line.push_str(&format!("\n    approval policy: {}", change.text()));
            }
            if !after.hidden.is_empty() {
                line.push_str(&format!(
                    "\n    approval policy not shown: {}",
                    after.hidden.join(",")
                ));
            }
        }
        if let Some(warning) = view.as_ref().and_then(|view| view.view.approve_warning()) {
            line.push_str(&format!("\n    {warning}"));
        }
        for finding in after.map_or(&[][..], |file| file.findings.as_slice()) {
            line.push_str(&format!(
                "\n    finding: {} ({}) {}",
                finding.rule.as_str(),
                finding.launcher,
                serde_json::to_string(&finding.args).unwrap_or_default()
            ));
        }
        text_lines.push(line);
        changes.push(entry);
    }
    let pins = crate::mcp::lockfile::LockFile::default();
    let mut spec = user_spec(paths, &outcome.entry, &pins);
    if let super::SpecOrigin::Git { git, .. } = &mut spec.origin {
        git.pin = Some(outcome.commit.clone());
    }
    let dry_run = options.dry_run;
    let moved = outcome.previous.as_ref() != Some(&outcome.commit);
    let mut text = if moved {
        format!(
            "{}{} Git source `{id}` from {} to {}{}",
            prefix(dry_run),
            if dry_run { "refreshed" } else { "Refreshed" },
            outcome.previous.as_ref().map_or("-", |pin| pin.short()),
            outcome.commit.short(),
            if outcome.rewrite {
                " (rewrite accepted)"
            } else {
                ""
            },
        )
    } else {
        format!(
            "Git source `{id}` is up to date at {}",
            outcome.commit.short()
        )
    };
    if changes.is_empty() {
        text.push_str("\n  no definition changed");
    }
    for line in text_lines {
        text.push_str(&line);
    }
    if !changes.is_empty() {
        text.push_str(
            "\n  a moved pin approves nothing: changed servers stay held until `dalo mcp approve`",
        );
    }
    Ok(Report::new(
        json!({
            "source": source_json_with(&spec, outcome.new.available),
            "previous_commit": outcome.previous.as_ref().map(|pin| pin.as_str()),
            "commit": outcome.commit.as_str(),
            "rewrite": outcome.rewrite,
            "recloned": outcome.recloned,
            "changes": changes,
            "dry_run": dry_run,
        }),
        text,
    ))
}

/// `source refresh` of a directory source: nothing to fetch.
fn directory_refresh(
    paths: &StorePaths,
    ui: &mut Ui<'_>,
    id: &str,
    config: &crate::mcp::config::Config,
    dry_run: bool,
) -> Result<Report> {
    ui.warn(&format!(
        "source `{id}` is a directory source; it is read as it is and has nothing to refresh"
    ));
    let pins = crate::mcp::lockfile::load(paths)?;
    let spec = crate::mcp::source::source_specs(paths, config, &pins)
        .into_iter()
        .find(|spec| spec.id == id)
        .ok_or_else(|| Error::SourceNotFound {
            id: id.to_owned(),
            suggestions: Vec::new(),
        })?;
    Ok(Report::new(
        json!({
            "source": source_json(&spec),
            "previous_commit": null,
            "commit": null,
            "rewrite": false,
            "recloned": false,
            "changes": [],
            "dry_run": dry_run,
        }),
        format!("Source `{id}` is a directory source; nothing to refresh"),
    ))
}
