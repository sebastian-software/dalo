use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use super::{LocationState, PermissionRules, RecordedState, StatusOptions, build_from};
use crate::mcp::approval::{self, ApprovalKey};
use crate::mcp::error::Result;
use crate::mcp::inventory::StoreView;
use crate::mcp::next::{SuggestedCommand, invocation};
use crate::mcp::resolver::{HoldReason, ProblemCode, Resolution, ServerResolution, Status};
use crate::mcp::source::{inherited, resolve_snapshots, scan, source_specs};
use crate::mcp::store::{Environment, StorePaths};
use crate::mcp::sync::Operation;
use crate::mcp::target::{Registry, TargetState};

/// Read-only MCP facts for the core status command.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CompactMcpSummary {
    /// Registered sources, including the built-in `local` source.
    pub configured_sources: usize,
    /// Distinct selected server names across the registry.
    pub selected_servers: usize,
    /// Selections pinned to an enabled inherited source with no approval or revocation.
    /// A full resolution also checks the current definition's hash and audit.
    pub pending_approvals: usize,
    /// Target entries with drift, interrupted writes or a planned sync change.
    pub drift_or_sync_needed: usize,
    /// Source problems, target location issues and entries with warnings or blocks.
    pub warnings_or_errors: usize,
    /// Enabled inherited sources whose checkouts require full MCP resolution.
    pub inherited_sources_unchecked: usize,
    /// A command to investigate or preview the next step, when one fits.
    pub next_command: Option<String>,
}

/// Summarizes an initialized MCP store, including named configuration roots.
///
/// Reads local files without acquiring locks, making writes or running a
/// subprocess. A missing store returns `None`. An unreadable store returns a
/// summary with an error count and a command for diagnosis. Inherited source
/// winners and approval hashes require a live Git inspection, so the counts
/// report only what is known without reading those checkouts.
#[must_use]
pub fn compact_summary(mcp_root: &Path, env: &Environment) -> Option<CompactMcpSummary> {
    let paths = StorePaths::new(mcp_root.to_owned());
    if !paths.is_initialized() {
        return None;
    }
    let parent = mcp_root.parent().filter(|_| mcp_root.ends_with("mcp"));
    let prefix = invocation(parent, env);
    Some(
        summarize(&paths, env, prefix.as_deref()).unwrap_or_else(|_| CompactMcpSummary {
            warnings_or_errors: 1,
            next_command: SuggestedCommand::Doctor.render(prefix.as_deref(), None),
            ..CompactMcpSummary::default()
        }),
    )
}

/// A Dalo team source whose checkout carries MCP server definitions while
/// the MCP store is not initialized.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamMcpOffer {
    /// The Dalo team source ID.
    pub source: String,
    /// `servers/*.toml` files in its checkout, an upper bound of what it offers.
    pub definitions: usize,
}

/// The team sources of the Dalo store at `dalo_root` whose checkout has
/// `servers/*.toml` files, for a hint before `dalo mcp init`.
///
/// Like [`compact_summary`] it runs no Git and takes no lock: it only lists
/// file names in the working tree and reads no definition. `dalo mcp` reads
/// definitions from the committed tree and checks them; this count only
/// says that there is something to look at.
#[must_use]
pub fn team_mcp_offers(dalo_root: &Path) -> Vec<TeamMcpOffer> {
    let paths = crate::store::StorePaths::new(dalo_root.to_owned());
    let Ok(config) = crate::store::read_config(&paths) else {
        return Vec::new();
    };
    config
        .sources
        .iter()
        .filter(|source| {
            source.kind == crate::source::SourceKind::Team
                && source.enabled
                && source.url.as_deref().is_some_and(|url| !url.is_empty())
        })
        .filter_map(|source| {
            // The scoped root as core Dalo resolves it: a subpath that leaves
            // the checkout, also through a symlinked directory on the way,
            // offers nothing.
            let root =
                crate::source::scoped_source_root(&source.path, source.subpath.as_deref()).ok()?;
            let servers = root.join("servers");
            if !std::fs::symlink_metadata(&servers).is_ok_and(|meta| meta.is_dir()) {
                return None;
            }
            let definitions = std::fs::read_dir(&servers)
                .ok()?
                .take(crate::mcp::source::MAX_ENTRIES)
                .filter_map(std::result::Result::ok)
                .filter(|entry| {
                    entry.file_name().to_str().is_some_and(|name| {
                        !name.starts_with('.')
                            && name.len() > ".toml".len()
                            && name.ends_with(".toml")
                    }) && entry.file_type().is_ok_and(|kind| kind.is_file())
                })
                .count();
            (definitions > 0).then(|| TeamMcpOffer {
                source: source.id.clone(),
                definitions,
            })
        })
        .collect()
}

fn summarize(
    paths: &StorePaths,
    env: &Environment,
    invocation: Option<&str>,
) -> Result<CompactMcpSummary> {
    let registry = Registry::load(paths)?;
    let state = TargetState::load(paths, &registry)?;
    let mut config = registry.view_all()?;
    inherited::extend(paths, &mut config)?;
    let approvals = approval::load(paths)?;
    let bindings = crate::mcp::binding::load(paths)?;
    let specs = source_specs(paths, &config);
    let unchecked_sources: BTreeSet<&str> = specs
        .iter()
        .filter(|spec| spec.inherited().is_some_and(|source| source.can_offer()))
        .map(|spec| spec.id.as_str())
        .collect();
    let mut summary = CompactMcpSummary {
        configured_sources: specs.len(),
        selected_servers: config.selections.len(),
        inherited_sources_unchecked: unchecked_sources.len(),
        ..CompactMcpSummary::default()
    };

    let mut deferred_by_target = BTreeSet::new();
    let mut resolutions: BTreeMap<&str, Resolution> = BTreeMap::new();
    let mut first_approval = None;
    let mut known_selections = Vec::new();
    for selection in &config.selections {
        let source = selection.source.as_deref();
        let deferred = !config.source_conflicts.contains_key(&selection.server)
            && source.map_or(!unchecked_sources.is_empty(), |id| {
                unchecked_sources.contains(id)
            });
        if !deferred {
            known_selections.push(selection.clone());
            continue;
        }
        let server = selection.server.as_str();
        if let Some(source) = source {
            let key = ApprovalKey::new(source, server);
            if !approvals.is_revoked(&key) && approvals.approval(&key).is_none() {
                summary.pending_approvals += 1;
                first_approval = first_approval.or_else(|| {
                    SuggestedCommand::Approve {
                        server,
                        source: Some(source),
                    }
                    .render(invocation, None)
                });
            }
        }
        // Keep ownership visible to the planner while the desired definition
        // is unknown. A local fallback or removal would be speculative here.
        for target in registry.targets_selecting(server) {
            deferred_by_target.insert(target.id.as_str());
            resolution_for(&mut resolutions, &target.id)
                .servers
                .push(ServerResolution {
                    name: server.to_owned(),
                    status: Status::Hold,
                    reason: Some(HoldReason::SourceUnavailable),
                    source: source.map(str::to_owned),
                    file: None,
                    harnesses: selection.harnesses.clone(),
                    definition: None,
                    gated: None,
                });
        }
    }

    let mut snapshots: Vec<_> = specs
        .iter()
        .filter(|spec| spec.inherited().is_none())
        .map(scan)
        .collect();
    let resolution = resolve_snapshots(&mut snapshots, &config, &known_selections, &approvals);
    let problems: Vec<_> = resolution
        .problems
        .iter()
        .filter(|problem| problem.code != ProblemCode::Shadowed)
        .collect();
    summary.warnings_or_errors += problems.len();
    let problem_target = problems
        .iter()
        .filter_map(|problem| problem.server.as_deref())
        .flat_map(|server| registry.targets_selecting(server))
        .map(|target| target.id.as_str())
        .min();
    for server in resolution.servers {
        for target in registry.targets_selecting(&server.name) {
            resolution_for(&mut resolutions, &target.id)
                .servers
                .push(server.clone());
        }
    }
    let mut store = StoreView {
        initialized: true,
        config,
        state: Default::default(),
        key: None,
        approvals,
        bindings,
    };
    let mut first_issue = None;
    let mut first_change = None;
    let mut scoped = paths.clone();
    for target in registry.targets.values() {
        store.state = state.view(Some(&target.id));
        let resolved = resolutions.remove(target.id.as_str());
        if resolved.is_none() && store.state.records.is_empty() && store.state.rules.is_empty() {
            continue;
        }
        let resolved = resolved.unwrap_or_else(empty_resolution);
        scoped.target = Some(target.clone());
        let status = build_from(
            &scoped,
            &target.environment(env),
            &StatusOptions::default(),
            &store,
            &resolved,
            &mut Vec::new(),
        );
        for location in status.harnesses {
            let location_issue = match location.state {
                LocationState::Failed
                | LocationState::LocationChanged
                | LocationState::Unsupported => true,
                LocationState::NotPresent => {
                    !store.state.records.is_empty()
                        || resolved
                            .servers
                            .iter()
                            .any(|server| server.status == Status::Resolved)
                }
                LocationState::Read => false,
            };
            if location_issue {
                summary.warnings_or_errors += 1;
                first_issue.get_or_insert(target.id.as_str());
            }
            for entry in location.entries {
                if entry.recorded == RecordedState::Pending
                    || matches!(
                        entry.operation,
                        Some(
                            Operation::Add
                                | Operation::Update
                                | Operation::Remove
                                | Operation::Drift
                                | Operation::Vanished
                                | Operation::Orphaned
                        )
                    )
                    || matches!(entry.permission_rules, Some(PermissionRules::Missing(_)))
                {
                    summary.drift_or_sync_needed += 1;
                    first_change.get_or_insert(target.id.as_str());
                }
                if entry.operation.is_some_and(|operation| {
                    operation.blocks() && operation != Operation::LocationChanged
                }) || !entry.management_notices.is_empty()
                    || !entry.missing_variables.is_empty()
                {
                    summary.warnings_or_errors += 1;
                    first_issue.get_or_insert(target.id.as_str());
                }
            }
        }
    }
    summary.next_command = if let Some(target) = first_issue {
        SuggestedCommand::Doctor.render(invocation, Some(target))
    } else if first_approval.is_some() {
        first_approval
    } else if let Some(target) = first_change {
        SuggestedCommand::Sync.render(invocation, Some(target))
    } else if let Some(target) = problem_target {
        SuggestedCommand::Resolve.render(invocation, Some(target))
    } else if !deferred_by_target.is_empty() {
        // A selection from an unchecked team source may hold a changed
        // definition for approval; only the full inspection of `next` knows.
        // `next` without `--target` inspects the default targets only and
        // `--target` one named target, so selections that span a named
        // target and anything else need every target inspected.
        let named = deferred_by_target
            .iter()
            .copied()
            .filter(|id| {
                registry
                    .targets
                    .get(*id)
                    .is_some_and(|target| target.config_dir.is_some())
            })
            .collect::<Vec<_>>();
        let defaults = deferred_by_target.iter().any(|id| {
            registry
                .targets
                .get(*id)
                .is_some_and(|target| target.config_dir.is_none())
        });
        match named.as_slice() {
            [] => SuggestedCommand::Next.render(invocation, None),
            [only] if !defaults => SuggestedCommand::Next.render(invocation, Some(only)),
            _ => SuggestedCommand::NextAllTargets.render(invocation, None),
        }
    } else if !problems.is_empty() {
        SuggestedCommand::Resolve.render(invocation, None)
    } else {
        None
    };
    Ok(summary)
}

fn empty_resolution() -> Resolution {
    Resolution {
        servers: Vec::new(),
        problems: Vec::new(),
    }
}

fn resolution_for<'a, 'id>(
    resolutions: &'a mut BTreeMap<&'id str, Resolution>,
    id: &'id str,
) -> &'a mut Resolution {
    resolutions.entry(id).or_insert_with(empty_resolution)
}

#[cfg(test)]
mod tests;
