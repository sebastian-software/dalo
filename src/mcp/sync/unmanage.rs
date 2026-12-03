//! The `unmanage` command: drops write-state records and selections, and
//! leaves the harness entries as they are. For Claude Code it also drops the
//! server's permission-rule records (d-mcp ADR 0009): the rules stay in the
//! settings file as manual rules, and the report names each of them in
//! `rules_left_behind`, because a leftover `allow` also applies to a later
//! server with the same name.

use std::collections::BTreeSet;

use serde_json::json;

use crate::mcp::config::{Config, Harness, HarnessSet, Selection};
use crate::mcp::error::{Error, Result};
use crate::mcp::hashkey;
use crate::mcp::output::Report;
use crate::mcp::state::{self, RecordKey, State};
use crate::mcp::store::{StoreLock, StorePaths};
use crate::mcp::suggest::suggest;

/// How dropping harnesses changed a server's selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SelectionChange {
    /// The selection changed (and `config.toml` must be written).
    pub(crate) changed: bool,
    /// The selection was `all` and became an explicit list (or was
    /// removed).
    pub(crate) converted: bool,
    /// The selection was removed, because no harness is left.
    pub(crate) removed: bool,
}

/// Drops `harnesses` from the selection of `server`, in memory. A selection
/// of `all` becomes an explicit list of the known harnesses minus the
/// dropped ones; an empty result removes the selection.
pub(crate) fn drop_from_selection(
    config: &mut Config,
    server: &str,
    harnesses: &BTreeSet<Harness>,
) -> SelectionChange {
    let Some(before) = config.selection(server).cloned() else {
        return SelectionChange::default();
    };
    let current: BTreeSet<Harness> = match &before.harnesses {
        HarnessSet::All => Harness::ALL.into_iter().collect(),
        HarnessSet::Only(set) => set.clone(),
    };
    if current.is_disjoint(harnesses) {
        return SelectionChange::default();
    }
    let after: BTreeSet<Harness> = current.difference(harnesses).copied().collect();
    let converted = before.harnesses == HarnessSet::All;
    if after.is_empty() {
        config.unselect(server);
    } else {
        config.select(Selection {
            native_source: before.native_source,
            source: before.source,
            server: server.to_owned(),
            harnesses: HarnessSet::Only(after.clone()),
        });
    }
    SelectionChange {
        changed: true,
        converted,
        removed: after.is_empty(),
    }
}

/// Releases records under a store lock the caller holds, together with
/// [`release_selections_under_lock`]: removes them from `state`, writes
/// `state.toml`, then drops their harnesses from the
/// selections in `config` and writes `config.toml` when a selection
/// changed. The harness entries are left as they are; this is `unmanage`
/// for a command that already holds the lock (`uninstall`). The state goes
/// first, as in `unmanage`.
///
/// The two writes are two calls, [`release_under_lock`] for the state and
/// then [`release_selections_under_lock`], so the caller knows which one an
/// error stopped: after a failed state write nothing changed; after a
/// failed config write the records are already released.
///
/// # Errors
///
/// The store write errors.
pub(crate) fn release_under_lock(
    paths: &StorePaths,
    lock: &StoreLock,
    state: &mut State,
    keys: &[RecordKey],
    warnings: &mut Vec<String>,
) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    for key in keys {
        state.records.remove(key);
    }
    warnings.extend(state::save(paths, lock, state)?.map(|w| w.to_string()));
    Ok(())
}

/// The second write of a release (see [`release_under_lock`]): drops the
/// harnesses of the released `keys` from the selections in `config` and
/// writes `config.toml` when a selection changed.
///
/// # Errors
///
/// The store write errors.
pub(crate) fn release_selections_under_lock(
    paths: &StorePaths,
    lock: &StoreLock,
    config: &mut Config,
    keys: &[RecordKey],
    warnings: &mut Vec<String>,
) -> Result<()> {
    let mut changed = false;
    let servers: BTreeSet<&str> = keys.iter().map(|key| key.name.as_str()).collect();
    for server in servers {
        let harnesses: BTreeSet<Harness> = keys
            .iter()
            .filter(|key| key.name == server)
            .map(|key| key.harness)
            .collect();
        changed |= drop_from_selection(config, server, &harnesses).changed;
    }
    if changed {
        warnings.extend(paths.save_config(lock, config)?.map(|w| w.to_string()));
    }
    Ok(())
}

/// Runs `unmanage`: removes the write-state records of a server (for the
/// given harnesses, or every harness with a record) and drops those
/// harnesses from its selection. The harness entries are left as they are.
/// Unless `harnesses` leaves out Claude Code, the server's permission-rule
/// records go too (also without an entry record), nothing is written to the
/// settings file, and `rules_left_behind` names each rule.
///
/// # Errors
///
/// [`Error::NotManaged`] when no record matches, plus the store errors.
pub fn unmanage(
    paths: &StorePaths,
    server: &str,
    harnesses: &BTreeSet<Harness>,
    dry_run: bool,
    warnings: &mut Vec<String>,
) -> Result<Report> {
    unmanage_with(
        paths,
        server,
        harnesses,
        dry_run,
        warnings,
        &UnmanageHooks::default(),
    )
}

/// The atomic save boundaries of an ownership release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseBoundary {
    /// Before releasing ownership and saving its recovery intent.
    State,
    /// Before persisting the reduced selections.
    Config,
    /// Before removing the completed recovery intent.
    Cleanup,
}

/// Deterministic failure seams; never configured through the environment.
#[derive(Default)]
pub struct UnmanageHooks<'a> {
    /// Called immediately before a save; errors leave that save unattempted.
    pub before_save: Option<&'a dyn Fn(ReleaseBoundary) -> Result<()>>,
}

/// Runs `unmanage` with deterministic save-boundary hooks.
///
/// # Errors
/// The same errors as [`unmanage`], including interrupted release recovery.
pub fn unmanage_with(
    paths: &StorePaths,
    server: &str,
    harnesses: &BTreeSet<Harness>,
    dry_run: bool,
    warnings: &mut Vec<String>,
    hooks: &UnmanageHooks<'_>,
) -> Result<Report> {
    let boundary = |step| hooks.before_save.map_or(Ok(()), |hook| hook(step));
    paths.require_initialized()?;
    let normalized_harnesses: BTreeSet<Harness> =
        if paths.target.is_none() && !paths.release_targets.is_empty() {
            Harness::ALL
                .into_iter()
                .filter(|h| {
                    paths
                        .release_targets
                        .iter()
                        .any(|id| id == crate::mcp::target::default_id(*h))
                        && (harnesses.is_empty() || harnesses.contains(h))
                })
                .collect()
        } else {
            harnesses.clone()
        };
    let harnesses = &normalized_harnesses;
    let lock = if dry_run {
        None
    } else {
        Some(StoreLock::acquire(paths)?)
    };
    let mut config = paths.load_config()?;
    let mut state = state::load(paths)?;
    // Every mutating command creates a missing display-hash key.
    if let Some(lock) = &lock {
        warnings
            .extend(hashkey::ensure_under_lock(paths, lock)?.map(|warning| warning.to_string()));
    }
    let request_scope = super::release::scope(paths, harnesses);
    let matching = state
        .releases
        .iter()
        .position(|r| r.server == server && r.scope == request_scope);
    if matching.is_none() {
        super::release::guard(paths, &[server.to_owned()].into(), harnesses)?;
    }
    let mut intent = match matching {
        Some(index) => state.releases[index].clone(),
        None => super::release::plan(paths, &config, &state, server, harnesses)?,
    };
    let target = paths.target.as_ref().map(|t| t.id.clone());
    let index = intent
        .steps
        .iter()
        .position(|step| step.target == target)
        .ok_or_else(|| {
            super::release::error(paths, &intent, "request scope differs from pending release")
        })?;
    let mut step = intent.steps[index].clone();
    if step.harnesses.is_empty() {
        let records = state.records.keys().map(|key| key.name.as_str());
        let selections = config.selections.iter().map(|s| s.server.as_str());
        return Err(Error::NotManaged {
            server: server.to_owned(),
            suggestions: suggest(server, records.chain(selections)),
        });
    }
    let current = super::release::selection(&config, server);
    if !step.completed
        && !super::release::same_selection(&current, &step.before, &step.harnesses)
        && !super::release::same_selection(&current, &step.after, &step.harnesses)
    {
        return Err(super::release::error(
            paths,
            &intent,
            "selection changed; restore the recorded selection before retry",
        ));
    }
    let removed: BTreeSet<Harness> = step
        .harnesses
        .iter()
        .filter_map(|s| match s.as_str() {
            "claude" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            _ => None,
        })
        .collect();
    let rule_keys = &step.rules;
    let local_policy_released = step.local_policy;
    let notice = local_policy_released.then_some("The complete native Codex entry, connection and machine-local approvals remain unchanged; the server remains configured and potentially callable. This is not server removal or security revocation.");
    let mut change = drop_from_selection(&mut config, server, &removed);
    // Keep the original disclosure when config already reached its post-state.
    change.converted =
        step.before.as_deref() == Some(&["all".to_owned()]) && step.before != step.after;
    change.removed = step.before.is_some() && step.after.is_none();
    if let Some(lock) = &lock
        && !step.completed
    {
        let journal = intent.steps.iter().any(|step| step.before != step.after);
        if !step.released {
            state
                .records
                .retain(|key, _| key.name != server || !removed.contains(&key.harness));
            state
                .rules
                .retain(|key, _| key.server() != server || !removed.contains(&Harness::Claude));
            step.released = true;
            intent.steps[index] = step.clone();
            if journal {
                if let Some(position) = matching {
                    state.releases[position] = intent.clone();
                } else {
                    state.releases.push(intent.clone());
                }
            }
            warnings.extend(
                boundary(ReleaseBoundary::State)
                    .and_then(|()| state::save(paths, lock, &state))
                    .map_err(|_| {
                        super::release::error(
                            paths,
                            &intent,
                            "initial state save failed (ownership unchanged)",
                        )
                    })?
                    .map(|w| w.to_string()),
            );
        }
        if change.changed {
            warnings.extend(
                boundary(ReleaseBoundary::Config)
                    .and_then(|()| paths.save_config(lock, &config))
                    .map_err(|_| {
                        super::release::error(
                            paths,
                            &intent,
                            "config save failed (ownership released)",
                        )
                    })?
                    .map(|w| w.to_string()),
            );
        }
        if journal {
            intent.steps[index].completed = true;
            let position = state
                .releases
                .iter()
                .position(|r| r.server == server && r.scope == request_scope)
                .expect("release was journaled under this lock");
            if intent.steps.iter().all(|s| s.completed) {
                state.releases.remove(position);
            } else {
                state.releases[position] = intent.clone();
            }
            warnings.extend(
                boundary(ReleaseBoundary::Cleanup)
                    .and_then(|()| state::save(paths, lock, &state))
                    .map_err(|_| {
                        super::release::error(
                            paths,
                            &intent,
                            "cleanup save failed (config persisted)",
                        )
                    })?
                    .map(|w| w.to_string()),
            );
        }
    }
    let SelectionChange {
        converted,
        removed: selection_removed,
        ..
    } = change;
    let names: Vec<&str> = removed.iter().map(|harness| harness.as_str()).collect();
    let selection: Option<Vec<&str>> = config.selection(server).map(|s| s.harnesses.names());
    let mut text = format!(
        "{}{} `{server}` for {}; the entries are left as they are",
        if dry_run { "Dry run: would have " } else { "" },
        if dry_run { "unmanaged" } else { "Unmanaged" },
        names.join(", ")
    );
    if converted {
        text.push_str(&format!(
            "\nThe selection `all` became an explicit list: {}",
            selection
                .as_ref()
                .map_or_else(|| "(none)".to_owned(), |s| s.join(", "))
        ));
    }
    if selection_removed {
        text.push_str(&format!("\nThe selection of `{server}` was removed"));
    }
    if let Some(notice) = notice {
        text.push_str(&format!("\n{notice}"));
    }
    // `RuleKey` sorts by settings path, array and rule.
    for key in rule_keys {
        text.push_str(&format!(
            "\n{} permission rule `{}` ({}) in {}: dalo mcp no longer owns it",
            if dry_run {
                "Would leave behind the"
            } else {
                "Left behind the"
            },
            key.rule,
            key.array.as_str(),
            key.settings.display()
        ));
    }
    let rules_left_behind = (!rule_keys.is_empty()).then(|| {
        rule_keys
            .iter()
            .map(|key| {
                json!({
                    "settings": key.settings,
                    "array": key.array.as_str(),
                    "rule": key.rule,
                })
            })
            .collect::<Vec<_>>()
    });
    Ok(Report::new(
        json!({
            "server": server,
            "harnesses": names,
            "selection": selection,
            "converted_from_all": converted,
            "selection_removed": selection_removed,
            "dry_run": dry_run,
            "local_policy_released": local_policy_released,
            "notice": notice,
            "rules_left_behind": rules_left_behind,
        }),
        text,
    ))
}

#[cfg(test)]
mod recovery_tests;
