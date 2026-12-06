//! The shared resolution pipeline: scan, validate, apply the approval and
//! audit gate, resolve. `resolve`, `status`, `inventory`, `doctor`, `adopt`
//! and `sync` all go through it, so they agree on every server.

use crate::mcp::adapter;
use std::collections::BTreeSet;

use crate::mcp::approval::{ApprovalKey, Approvals, Orphan};
use crate::mcp::audit::audit;
use crate::mcp::config::{Config, Selection, SourceEntry};
use crate::mcp::resolver::{
    HoldReason, Problem, ProblemCode, Resolution, ServerResolution, SourceSnapshot, Status,
    resolve_with_detached,
};
use crate::mcp::store::StorePaths;
use crate::mcp::validate::validate;

use super::{scan, source_specs};

/// Scans local directories and inherited Dalo team checkouts. Only inherited
/// checkouts require a live Git inspection.
pub fn load_snapshots(paths: &StorePaths, config: &Config) -> Vec<SourceSnapshot> {
    source_specs(paths, config).iter().map(scan).collect()
}

/// Validates scanned snapshots against every adapter, applies the approval
/// and audit gate (`approvals` is `approvals.toml`) and resolves
/// `selections`. `adopt` calls this with a
/// candidate injected into the snapshots and its own selections; every other
/// caller uses [`load_resolution`].
pub fn resolve_snapshots(
    snapshots: &mut [SourceSnapshot],
    config: &Config,
    selections: &[Selection],
    approvals: &Approvals,
) -> Resolution {
    prepare_snapshots(snapshots, config, approvals);
    let available = if config.source_conflicts.is_empty() {
        std::borrow::Cow::Borrowed(selections)
    } else {
        std::borrow::Cow::Owned(
            selections
                .iter()
                .filter(|selection| !config.source_conflicts.contains_key(&selection.server))
                .cloned()
                .collect(),
        )
    };
    let mut resolution =
        resolve_with_detached(snapshots, &available, &detached_revoked(config, approvals));
    let problems = selections.iter().filter_map(|selection| {
        let name = selection.server.clone();
        let sources = config.source_conflicts.get(&name)?.iter().cloned().collect::<Vec<_>>().join(", ");
        let mut problem = Problem::new(ProblemCode::SourceUnavailable, format!(
            "stored source choices for `{name}` conflict ({sources}); choose one with `dalo mcp select {name} --source <id>`"
        ));
        problem.server = Some(name.clone());
        resolution.servers.push(ServerResolution {
            name,
            status: Status::Hold,
            reason: Some(HoldReason::SourceUnavailable),
            source: None,
            file: None,
            harnesses: selection.harnesses.clone(),
            definition: None,
            gated: None,
        });
        Some(problem)
    }).collect::<Vec<_>>();
    if !problems.is_empty() {
        resolution.servers.sort_by(|a, b| a.name.cmp(&b.name));
    }
    resolution.add_problems(problems);
    resolution.add_problems(
        orphaned_approvals(config, approvals)
            .iter()
            .map(Problem::orphaned_approval),
    );
    resolution
}

/// Whether `id` is a configured source whose definitions need approval.
fn needs_approval(config: &Config, id: &str) -> bool {
    config.source(id).is_some_and(SourceEntry::needs_approval)
}

/// The revoked markers whose source id is not a configured source that
/// needs approval (removed, or now a directory source). No snapshot carries
/// them, so the gate cannot; the resolver revokes their servers when no
/// source offers the name, so `source remove` never brings a revoked entry
/// back.
fn detached_revoked(config: &Config, approvals: &Approvals) -> BTreeSet<ApprovalKey> {
    approvals
        .revoked_keys()
        .filter(|key| !needs_approval(config, &key.source))
        .cloned()
        .collect()
}

/// The entries of `approvals` (approvals, accepted risks, revoked markers)
/// whose source id is not a configured source that needs approval (removed,
/// re-added with another URL and therefore another id, or now a directory
/// source). An orphaned approval or risk stays inactive; an orphaned revoked
/// marker still blocks its server should a source with that id come back,
/// and, while it does not, still revokes the server when no source offers
/// it. Both are reported as `orphaned_approval`.
pub fn orphaned_approvals(config: &Config, approvals: &Approvals) -> Vec<Orphan> {
    approvals.orphaned(|id| needs_approval(config, id))
}

/// Validates scanned snapshots against every adapter and applies the
/// approval and audit gate, without resolving. The approval commands use
/// this to find the definition they act on.
pub fn prepare_snapshots(snapshots: &mut [SourceSnapshot], config: &Config, approvals: &Approvals) {
    validate(snapshots, adapter::registry());
    apply_gate(snapshots, config, approvals);
}

/// The approval and audit gate. Every valid definition is audited; a
/// definition from a source of `config` that needs approval also gets its
/// verdict from `approvals`, keyed by the source id. Such a source's
/// snapshot also gets the names it carries a revoked marker for, valid,
/// invalid or not offered, so the resolver can remove what was revoked.
/// Directory sources get findings only (warnings).
fn apply_gate(snapshots: &mut [SourceSnapshot], config: &Config, approvals: &Approvals) {
    for snapshot in snapshots {
        let gated = needs_approval(config, &snapshot.id);
        snapshot.revoked = if gated {
            approvals
                .revoked_servers(&snapshot.id)
                .map(str::to_owned)
                .collect()
        } else {
            BTreeSet::new()
        };
        for file in &mut snapshot.files {
            let Ok(definition) = &file.outcome else {
                continue;
            };
            file.findings = audit(definition);
            file.gate = gated.then(|| {
                approvals.verdict(
                    &ApprovalKey::new(&snapshot.id, &definition.name),
                    &definition.definition_hash(),
                    &file.findings,
                )
            });
        }
    }
}

/// Resolves inherited offers using the shared source choice or store-wide
/// ownership. A conflicting journal is held just like conflicting pins.
pub(crate) fn remember_inherited_choices(
    config: &mut Config,
    snapshots: &[SourceSnapshot],
    state: &crate::mcp::target::TargetState,
    infer_unambiguous: bool,
    in_scope: impl Fn(&Selection) -> bool,
) -> bool {
    let mut changed = false;
    for selection in &mut config.selections {
        if selection.source.is_some()
            || config.source_conflicts.contains_key(&selection.server)
            || !in_scope(selection)
        {
            continue;
        }
        let mut offers = snapshots.iter().filter(|source| {
            source
                .files
                .iter()
                .any(|file| file.key.as_deref() == Some(&selection.server))
        });
        if !offers.clone().any(|source| source.inherited) {
            continue;
        }
        let mut recorded = state.recorded_sources(&selection.server);
        if recorded.len() > 1 {
            config
                .source_conflicts
                .insert(selection.server.clone(), recorded);
            continue;
        }
        selection.source = recorded.pop_first().or_else(|| {
            if !infer_unambiguous {
                return None;
            }
            selection.native_source.clone().or_else(|| {
                let only = offers.next()?;
                offers.next().is_none().then(|| only.id.clone())
            })
        });
        changed |= selection.source.is_some();
    }
    changed
}

/// Adds recorded choices to a read-only view before resolving it.
pub(crate) fn remember_recorded_choices(
    paths: &StorePaths,
    config: &mut Config,
    snapshots: &[SourceSnapshot],
) {
    if snapshots.iter().any(|snapshot| snapshot.inherited)
        && let Ok(registry) = crate::mcp::target::Registry::load(paths)
        && let Ok(state) = crate::mcp::target::TargetState::load(paths, &registry)
    {
        remember_inherited_choices(config, snapshots, &state, false, |_| true);
    }
}

/// Scans, validates, gates and resolves the selections of `config`.
pub fn load_resolution(paths: &StorePaths, config: &Config, approvals: &Approvals) -> Resolution {
    let mut snapshots = load_snapshots(paths, config);
    let mut config = config.clone();
    remember_recorded_choices(paths, &mut config, &snapshots);
    resolve_snapshots(&mut snapshots, &config, &config.selections, approvals)
}
