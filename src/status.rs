//! Status model and renderable command output.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::adopt::{
    AdoptReport, KeepReport, RemoveOwnedReport, ResolveListReport, TargetScanWarning, UnkeepReport,
    UnmanagedSkill,
};
use crate::agent::AgentInventoryWarning;
use crate::approval::{AcceptedRiskSummary, ApprovalListReport, ApprovalReport};
use crate::audit::{self, ActiveAuditFailure, AuditCoverage, AuditReport, AuditStatus};
use crate::autosync::{AutosyncMutationReport, AutosyncStatusReport};
use crate::catalog::{
    self, CatalogAdvanceReport, CatalogDrift, CatalogInspectReport, CatalogSelectReport,
};
use crate::doctor::{DoctorCode, DoctorFinding, DoctorReport, DoctorSeverity};
use crate::error::{DaloError, DaloResult};
use crate::hook::HookListReport;
use crate::instructions::{
    self, DiscoveredPack, InstructionBlockDrift, InstructionPackReport, TopicOverlap,
};
use crate::inventory::{InventoryWarning, InventoryWarningCode};
use crate::lockfile::{self, LockDrift, LockDriftCode};
use crate::materialize::{
    self, MaterializeOperation, MaterializeOperationStatus, MissingSkillCommand,
    SkillDeliveryReport, SyncReport,
};
pub use crate::mcp::CompactMcpSummary;
use crate::plan::InstallationPlan;
use crate::plugin::{PluginInventoryWarning, PluginResolution};
use crate::resolver::{self, Resolution};
use crate::source::{
    SourceAddReport, SourceConfig, SourceHeadCache, SourceKind, SourceListReport,
    SourceNamespaceReport, SourcePriorityReport, SourceProvenance, SourceRemoveReport,
};
use crate::store::{self, InitReport, StorePaths};
use crate::target::{TargetDetectReport, TargetLinkReport, TargetUnlinkReport};
use crate::team_manifest::{
    TeamCatalogUpdateReport, TeamManifestAction, TeamManifestMutationReport, TeamManifestView,
};
use crate::term;
use crate::tool::ToolListReport;

/// A non-local agent whose earlier exact approval no longer covers its package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StaleAgentApproval {
    /// Source-qualified agent reference.
    pub source_ref: String,
    /// Current canonical package hash that a new approval would bind.
    pub content_hash: String,
    /// Why the earlier approval no longer applies.
    pub pending_reason: crate::agent::AgentPendingReason,
}

/// Full status report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusReport {
    /// Store root.
    pub store: PathBuf,
    /// Local assistant freshness and delivery; advisory, never check-blocking.
    pub assistant: crate::assistant::AssistantStatusReport,
    /// Source scan summaries.
    pub sources: Vec<SourceStatus>,
    /// Configured materialization targets.
    pub targets: Vec<TargetStatus>,
    /// Inventory warnings.
    pub inventory_warnings: Vec<InventoryWarning>,
    /// Canonical agent-package inventory warnings.
    pub agent_inventory_warnings: Vec<AgentInventoryWarning>,
    /// Non-local agents whose earlier exact approval no longer applies,
    /// because the package changed or the approval predates content binding.
    /// They stay pending, and unprojected, until approved again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stale_agent_approvals: Vec<StaleAgentApproval>,
    /// Passive portable-plugin inventory warnings.
    pub plugin_inventory_warnings: Vec<PluginInventoryWarning>,
    /// Target-independent passive plugin resolution.
    pub plugins: PluginResolution,
    /// Shared typed multi-target planning facts when plugins are selected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installation_plan: Option<InstallationPlan>,
    /// Discovered plugin-local executable contracts and exact trust state.
    pub tools: ToolListReport,
    /// Discovered plugin-local hook contracts and independent trust state.
    pub hooks: HookListReport,
    /// Read-only native hook sidecar reconciliation state per linked provider.
    pub hook_targets: Vec<crate::hook_sync::HookTargetReport>,
    /// Read-only provider-native plugin package reconciliation state.
    pub plugin_targets: Vec<crate::plugin_projection::PluginTargetReport>,
    /// Resolution output.
    pub resolution: Resolution,
    /// Readiness of every declared release binary, joined for the human active-skill block.
    ///
    /// JSON already carries each active skill's declarations, so this is omitted there.
    #[serde(skip)]
    pub binary_states: Vec<crate::binary::BinaryStatusReport>,
    /// Dry-run materialization operations that expose target-level blockers.
    pub materialization: Vec<MaterializeOperation>,
    /// Target-aware delivery selections and provider artifact provenance.
    pub deliveries: Vec<SkillDeliveryReport>,
    /// Active skills whose deterministic security audit blocks sync.
    pub blocking_audits: Vec<String>,
    /// Pending-approval skills whose deterministic preflight blocks, so their
    /// next step is a review with `dalo audit` rather than a plain approval.
    ///
    /// Human hints only; JSON already reports pending skills.
    #[serde(skip)]
    pub pending_blocking_audits: BTreeSet<String>,
    /// Active skills whose security audit could not be completed.
    pub audit_failures: Vec<ActiveAuditFailure>,
    /// Previous-lock comparison against the live resolution.
    pub lock: LockStatus,
    /// Catalog source lock read or schema error, if present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_lock_error: Option<String>,
    /// Unmanaged skills found in linked targets.
    pub unmanaged_skills: Vec<UnmanagedSkill>,
    /// Non-fatal target directory scan warnings.
    pub target_warnings: Vec<TargetScanWarning>,
    /// Discovered instruction packs (available and enabled).
    pub instruction_packs: Vec<DiscoveredPack>,
    /// Declared-topic overlaps among active instruction packs (advisory).
    pub instruction_pack_overlaps: Vec<TopicOverlap>,
    /// Active instruction blocks that are missing, malformed, or stale.
    pub instruction_block_drifts: Vec<InstructionBlockDrift>,
    /// Recovery guidance for each entry of `instruction_block_drifts`, in
    /// the same order. JSON already carries the drift itself.
    #[serde(skip)]
    pub instruction_drift_recoveries: Vec<instructions::InstructionDriftRecovery>,
    /// Global instruction blocks whose targets were all removed from
    /// `config.toml`. Sync leaves them and their lock entries in place and no
    /// longer refreshes them; their drift, if any, stays in
    /// `instruction_block_drifts`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub orphaned_instruction_blocks: Vec<instructions::OrphanedInstructionBlock>,
    /// Advisory Dalo 1.x -> 2.0 store migration / global instruction reconciliation plan,
    /// populated only when the store has pending declarative v2 migration or partial global packs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v2_migration: Option<crate::store_migration::StoreV2MigrationPlan>,
    /// Native scheduler installation and latest durable run state.
    pub autosync: AutosyncStatusReport,
    /// Enabled tracking team sources whose checkout has local changes, which
    /// makes the next `sync` refuse to refresh them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirty_sources: Vec<String>,
    /// Enabled tracking team sources whose local-change check failed, so
    /// whether the next `sync` stops on them is unknown. They are not
    /// reported as clean.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirty_check_failures: Vec<DirtyCheckFailure>,
    /// Team catalog declarations whose skill selectors do not resolve, so
    /// sync skips them: synced catalogs keep their previous selection, new
    /// ones are not added. Advisory; `status --check` does not count them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub degraded_team_catalogs: Vec<crate::team_manifest::DegradedTeamCatalog>,
    /// Compact read-only MCP summary when the sibling MCP store is initialized.
    ///
    /// Populated only for global/explicit-store `dalo status` invocations;
    /// omitted in project scope and whenever the MCP store is uninitialized.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<CompactMcpSummary>,
    /// Team sources whose checkout has MCP server definitions while the MCP
    /// store is not initialized; populated where `mcp` would be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_team_offers: Vec<crate::mcp::TeamMcpOffer>,
}

/// A tracking source whose local-change check could not run to completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DirtyCheckFailure {
    /// Source ID.
    pub source_id: String,
    /// Why `git status` could not answer.
    pub error: String,
}

/// Compact state-aware guidance for an entry point or repeated initialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NextActionReport {
    /// Store root.
    pub store: PathBuf,
    /// Whether the store has its configuration file.
    pub initialized: bool,
    /// Number of enabled linked targets.
    pub linked_targets: usize,
    /// Number of configured sources.
    pub sources: usize,
    /// Number of currently active skills.
    pub active_skills: usize,
    /// Number of skills awaiting approval.
    pub pending_approvals: usize,
    /// Current onboarding or synchronization state.
    pub state: NextActionState,
    /// Short explanation of the recommended action or healthy state.
    pub message: String,
    /// One copyable command, absent when the store is fully synchronized.
    pub command: Option<String>,
}

/// State selected for the single next action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NextActionState {
    /// The store still needs to be initialized.
    Uninitialized,
    /// No enabled target is linked.
    NoTarget,
    /// No source exposes a skill yet.
    NoSkills,
    /// A skill needs an explicit approval record.
    PendingApproval,
    /// The live resolution or materialized links need synchronization.
    SyncNeeded,
    /// A problem needs the full status report before it can be resolved.
    NeedsAttention,
    /// The store has no outstanding next action.
    Synced,
}

/// User lock status derived during `status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LockStatus {
    /// User lock path.
    pub path: PathBuf,
    /// Persisted schema version.
    pub schema_version: u32,
    /// Drift between the previous lock and the live resolution.
    pub drift: Vec<LockDrift>,
}

/// One source status entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceStatus {
    /// Source ID.
    pub id: String,
    /// Source kind.
    pub kind: SourceKind,
    /// Source path.
    pub path: PathBuf,
    /// Priority.
    pub priority: i32,
    /// Optional prefix applied to every materialized skill from this source.
    pub namespace: Option<String>,
    /// Whether the source is enabled.
    pub enabled: bool,
    /// Whether the source path exists.
    pub exists: bool,
    /// Number of scanned skills.
    pub skill_count: usize,
    /// Number of scanned canonical agent packages.
    pub agent_count: usize,
    /// Number of scanned valid passive plugin packages.
    pub plugin_count: usize,
    /// Optional non-fatal scan error.
    pub error: Option<String>,
    /// Origin and pin information assembled without network access.
    pub provenance: SourceProvenance,
}

/// One configured target shown by `status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetStatus {
    /// Logical target ID.
    pub id: String,
    /// Target directory.
    pub path: PathBuf,
    /// Whether the target is enabled for materialization.
    pub linked: bool,
    /// Whether the target directory exists.
    pub exists: bool,
}

/// Build the current status report.
#[must_use = "the status report should be rendered or inspected"]
pub fn build_status_report(store_root: &Path) -> DaloResult<StatusReport> {
    build_status_report_with(store_root, PendingAuditHints::Compute)
}

/// Build the status report for JSON output.
///
/// JSON does not carry the pending-approval audit hints, so this skips the
/// work that only the human next steps need.
pub(crate) fn build_json_status_report(store_root: &Path) -> DaloResult<StatusReport> {
    build_status_report_with(store_root, PendingAuditHints::Skip)
}

/// Whether a status report settles which pending skills need a review first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingAuditHints {
    Compute,
    Skip,
}

fn build_status_report_with(
    store_root: &Path,
    pending_audit_hints: PendingAuditHints,
) -> DaloResult<StatusReport> {
    let paths = StorePaths::new(store_root.to_path_buf());
    let config = store::read_config(&paths)?;
    let approvals = store::read_approvals(&paths)?;
    let previous_lock = store::read_user_lock(&paths)?;
    let state = store::read_state(&paths)?;
    let (source_lock, source_lock_error) = match catalog::read_source_lock(&paths) {
        Ok(source_lock) => (Some(source_lock), None),
        Err(error) => (
            None,
            Some(format!(
                "catalog source lock `{}` could not be read: {error}; repair or restore it, then rerun `dalo status --check`",
                paths.source_lock_file.display()
            )),
        ),
    };

    // The shared pipeline scans every enabled source once and resolves it; we
    // reuse its per-source scan outcomes here for the status detail instead of
    // re-scanning. Disabled sources are not scanned, so we render them directly.
    let resolved =
        resolver::resolve_from_config_with_plugin_inventories(&config, approvals.approvals.clone());
    let plugin_inventories = resolver::plugin_inventories(&resolved);
    let reconciliation_inventories = resolver::inventories_with_plugins(&resolved);
    let live = resolved.live;
    let binary_states = {
        let scanned = live
            .scans
            .iter()
            .filter_map(|scan| scan.inventory.clone())
            .collect::<Vec<_>>();
        crate::binary::list_from_inventories(
            &paths,
            &config.sources,
            &approvals.approvals,
            &scanned,
        )
        .binaries
    };
    let scan_by_id = live
        .scans
        .iter()
        .map(|scan| (scan.source.id.as_str(), scan))
        .collect::<std::collections::BTreeMap<_, _>>();

    let mut sources = Vec::new();
    let mut inventory_warnings = Vec::new();
    let mut agent_inventory_warnings = Vec::new();
    let mut plugin_inventory_warnings = Vec::new();
    let mut source_head_cache = SourceHeadCache::default();
    // Provenance and the live lock below need the HEAD of every non-local
    // source and of each enabled local one. Those reads are independent, so
    // resolve them together instead of one at a time.
    let head_sources = config
        .sources
        .iter()
        .filter(|source| source.kind != SourceKind::Local || source.enabled)
        .collect::<Vec<_>>();
    source_head_cache.prefetch(&head_sources);

    for source in &config.sources {
        let status = if let Some(scan) = scan_by_id.get(source.id.as_str()) {
            if let Some(inventory) = &scan.inventory {
                inventory_warnings.extend(inventory.warnings.iter().cloned());
                agent_inventory_warnings.extend(inventory.agent_warnings.iter().cloned());
                plugin_inventory_warnings.extend(inventory.plugin_warnings.iter().cloned());
            }
            SourceStatus {
                id: source.id.clone(),
                kind: source.kind,
                path: source.path.clone(),
                priority: source.priority,
                namespace: source.namespace.clone(),
                enabled: true,
                exists: source.path.exists(),
                skill_count: scan.inventory.as_ref().map_or(0, |inv| inv.skills.len()),
                agent_count: scan.inventory.as_ref().map_or(0, |inv| inv.agents.len()),
                plugin_count: scan.inventory.as_ref().map_or(0, |inv| inv.plugins.len()),
                error: scan.error.clone(),
                provenance: crate::source::source_provenance_with_head_cache(
                    source,
                    source_lock.as_ref(),
                    &mut source_head_cache,
                ),
            }
        } else {
            SourceStatus {
                id: source.id.clone(),
                kind: source.kind,
                path: source.path.clone(),
                priority: source.priority,
                namespace: source.namespace.clone(),
                enabled: false,
                exists: source.path.exists(),
                skill_count: 0,
                agent_count: 0,
                plugin_count: 0,
                error: None,
                provenance: crate::source::source_provenance_with_head_cache(
                    source,
                    source_lock.as_ref(),
                    &mut source_head_cache,
                ),
            }
        };
        sources.push(status);
    }

    // Skipped team catalogs are reported on their own, including new ones
    // that have no source entry yet. They are advisory here and never change
    // a source's scan error, so `status --check` keeps its 2.x result.
    let degraded_team_catalogs =
        crate::team_manifest::team_catalog_selection_health(&paths, &config).degraded;
    sources.sort_by(|left, right| {
        left.priority
            .cmp(&right.priority)
            .then_with(|| left.id.cmp(&right.id))
    });
    inventory_warnings.sort_by(|left, right| left.path.cmp(&right.path));
    agent_inventory_warnings.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.code.as_str().cmp(right.code.as_str()))
    });
    plugin_inventory_warnings.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.code.as_str().cmp(right.code.as_str()))
    });

    let mut targets = state
        .targets
        .iter()
        .map(|target| TargetStatus {
            id: target.id.clone(),
            path: target.path.clone(),
            linked: target.enabled,
            exists: target.path.exists(),
        })
        .collect::<Vec<_>>();
    targets.sort_by(|left, right| left.id.cmp(&right.id));

    let audits = audit::audit_active_skills_with_config(&paths, &live.resolution, false, &config);
    let pending_blocking_audits = if pending_audit_hints == PendingAuditHints::Compute {
        audit::blocking_pending_skills(&paths, &live.resolution, &config)
    } else {
        BTreeSet::new()
    };
    let audit_degraded_sources = live.degraded_sources(&audits.failures);
    let stale_agent_approvals = live
        .agents
        .pending_approval_agents
        .iter()
        .filter_map(|agent| {
            let reason = agent.pending_reason?;
            reason.is_stale_approval().then(|| StaleAgentApproval {
                source_ref: agent.agent.source_ref.clone(),
                content_hash: agent.agent.content_hash.clone(),
                pending_reason: reason,
            })
        })
        .collect::<Vec<_>>();
    let mut plugins = live.plugins;
    let mut live_resolution = live.resolution;
    for failure in &audits.failures {
        if let Some(source) = sources
            .iter_mut()
            .find(|source| source.id == failure.source_id)
        {
            let reason = format!(
                "security audit failed for {}: {}",
                failure.source_ref, failure.reason
            );
            source.error = Some(
                source
                    .error
                    .as_ref()
                    .map_or(reason.clone(), |existing| format!("{existing}; {reason}")),
            );
        }
    }
    resolver::degrade_audit_failures(&mut live_resolution, &audits.failures);
    let active_instruction_refs = crate::instructions::globally_enabled_pack_refs(&config);
    crate::plugin::apply_component_resolution(
        &mut plugins,
        &live_resolution,
        &live.agents,
        &active_instruction_refs,
    );
    let materialization = materialize::materialize_with_degraded_sources(
        &paths,
        &live_resolution,
        true,
        &audit_degraded_sources,
    )?;
    let tools = crate::tool::list_from_inventories_with_head_cache(
        &paths,
        &config.sources,
        &approvals.approvals,
        &plugin_inventories,
        &mut source_head_cache,
    );
    let hooks = crate::hook::list_from_inventories_with_head_cache(
        &paths,
        &config.sources,
        &approvals.approvals,
        &plugin_inventories,
        &tools.tools,
        &mut source_head_cache,
    )?;
    let selected_plugin_refs = plugins
        .plugins
        .iter()
        .filter(|plugin| plugin.state == crate::plugin::PluginState::Selected)
        .map(|plugin| plugin.source_ref.clone())
        .collect::<Vec<_>>();
    let hook_targets = crate::hook_sync::reconcile_with_hooks(
        &paths,
        &state,
        &selected_plugin_refs,
        &hooks.hooks,
        true,
    )?;
    let plugin_targets = crate::plugin_projection::reconcile(
        &paths,
        &state,
        &plugins,
        &reconciliation_inventories,
        &tools.tools,
        &hooks.hooks,
        true,
    )?;
    let mut installation_plan = (!plugins.plugins.is_empty()).then(|| {
        crate::plan::build_from_facts_with_active_skills(
            store_root,
            &state,
            &plugins,
            &reconciliation_inventories,
            &materialization.resolution.active_skills,
            &materialization.operations,
            None,
        )
    });
    if let Some(plan) = installation_plan.as_mut() {
        crate::plan::attach_tool_status_from_report(plan, &tools.tools);
        crate::plan::attach_hook_status_from_report_with_state(plan, &hooks.hooks, &state);
        plan.native_plugins = plugin_targets.clone();
    }
    let live_lock = lockfile::build_user_lock_with_head_cache(
        &config.sources,
        &materialization.resolution,
        Some(&materialization),
        Some(&plugins),
        &mut source_head_cache,
    );
    let deliveries = materialization.deliveries;
    let resolution = materialization.resolution;
    let mut drift = lockfile::compare_user_lock(&previous_lock, &live_lock);
    suppress_initial_local_source_drift(&previous_lock, &mut drift);
    let assistant = crate::assistant::status(&paths);
    if assistant.state == crate::assistant::AssistantState::Current
        && !assistant.delivered_paths.is_empty()
    {
        // First-use companion delivery deliberately does not acknowledge a
        // whole-store sync. Its known administrative skill needs no such sync.
        drift.retain(|item| {
            !(item.code == crate::lockfile::LockDriftCode::ActiveAdded
                && item.subject == "local:dalo")
        });
    }
    let lock = LockStatus {
        path: paths.lock_file.clone(),
        schema_version: previous_lock.schema_version,
        drift,
    };
    let unmanaged_scan = crate::adopt::discover_unmanaged_skill_scan(&paths)?;

    let instruction_packs = instructions::discover_packs(
        &paths,
        &config.sources,
        &previous_lock.active_instruction_packs,
    );
    let active_packs = instruction_packs
        .iter()
        .filter(|pack| pack.enabled)
        .cloned()
        .collect::<Vec<_>>();
    let instruction_pack_overlaps = instructions::topic_overlaps(&active_packs);
    let (instruction_block_drifts, orphaned_instruction_blocks) =
        instructions::review_instruction_blocks(
            &paths,
            &config.sources,
            &config.instructions.global,
            &state.targets,
            &previous_lock.active_instruction_packs,
        );
    let global_instruction_refs = instructions::globally_enabled_pack_refs(&config);
    let instruction_drift_recoveries = instruction_block_drifts
        .iter()
        .map(|drift| {
            let orphan = orphaned_instruction_blocks
                .iter()
                .find(|orphan| orphan.matches_drift(drift));
            instructions::instruction_drift_recovery(
                &paths,
                drift,
                &instruction_block_drifts,
                &global_instruction_refs,
                orphan,
            )
        })
        .collect();
    let autosync = crate::autosync::status(&paths).unwrap_or_else(|error| AutosyncStatusReport {
        configured: config.settings.autosync,
        installed: paths.autosync_file.exists(),
        enabled: false,
        backend: None,
        schedule: None,
        executable: None,
        store: None,
        identifier: None,
        artifacts: Vec::new(),
        scheduler_error: Some(format!("autosync state could not be inspected: {error}")),
        disabled_reason: None,
        last_run: None,
    });

    let v2_migration = crate::store_migration::plan_v2_migration(&paths, None)
        .ok()
        .filter(|plan| plan.needs_migration);
    let (dirty_sources, dirty_check_failures) = check_dirty_tracking_sources(&config);

    Ok(StatusReport {
        store: store_root.to_path_buf(),
        assistant,
        sources,
        targets,
        inventory_warnings,
        agent_inventory_warnings,
        stale_agent_approvals,
        plugin_inventory_warnings,
        plugins,
        installation_plan,
        tools,
        hooks,
        hook_targets,
        plugin_targets,
        resolution,
        binary_states,
        materialization: materialization.operations,
        deliveries,
        blocking_audits: audits.blocking,
        pending_blocking_audits,
        audit_failures: audits.failures,
        lock,
        source_lock_error,
        unmanaged_skills: unmanaged_scan.unmanaged_skills,
        target_warnings: unmanaged_scan.warnings,
        instruction_packs,
        instruction_pack_overlaps,
        instruction_block_drifts,
        instruction_drift_recoveries,
        orphaned_instruction_blocks,
        v2_migration,
        autosync,
        dirty_sources,
        dirty_check_failures,
        degraded_team_catalogs,
        mcp: None,
        mcp_team_offers: Vec::new(),
    })
}

/// Enabled tracking team sources whose checkout has local changes.
///
/// The next `sync` stops on such a source before it refreshes anything, so
/// `status`, `status --json`, `status --check`, and `next` all surface them.
pub fn dirty_tracking_sources(store_root: &Path) -> DaloResult<Vec<String>> {
    let config = store::read_config(&StorePaths::new(store_root.to_path_buf()))?;
    Ok(dirty_tracking_sources_from_config(&config))
}

fn dirty_tracking_sources_from_config(config: &crate::config::UserConfig) -> Vec<String> {
    check_dirty_tracking_sources(config).0
}

/// Check enabled tracking team sources for local changes, one at a time.
///
/// Returns the IDs of sources with local changes and the sources whose check
/// failed. A failed check is never counted as clean; `doctor` reports it as a
/// warning. The checks stay serial because `git status` can run
/// user-configured filters that behave differently when several overlap.
fn check_dirty_tracking_sources(
    config: &crate::config::UserConfig,
) -> (Vec<String>, Vec<DirtyCheckFailure>) {
    let mut dirty = Vec::new();
    let mut failures = Vec::new();
    for source in config.sources.iter().filter(|source| {
        source.enabled
            && source.kind == SourceKind::Team
            && source.update_policy.as_deref() == Some("track")
            && source.path.is_dir()
    }) {
        match crate::git::is_dirty(&source.path) {
            Ok(true) => dirty.push(source.id.clone()),
            Ok(false) => {}
            Err(error) => failures.push(DirtyCheckFailure {
                source_id: source.id.clone(),
                error: error.to_string(),
            }),
        }
    }
    (dirty, failures)
}

/// Build compact onboarding guidance from the current store state.
#[must_use = "the next action should be rendered or inspected"]
pub fn build_next_action_report(store_root: &Path) -> DaloResult<NextActionReport> {
    let paths = StorePaths::new(store_root.to_path_buf());
    if !paths.config_file.exists() {
        return Ok(NextActionReport {
            store: store_root.to_path_buf(),
            initialized: false,
            linked_targets: 0,
            sources: 0,
            active_skills: 0,
            pending_approvals: 0,
            state: NextActionState::Uninitialized,
            message: "Initialize a store before adding targets or skills.".to_owned(),
            command: Some(store::dalo_command(store_root, "init")),
        });
    }

    let config = store::read_config(&paths)?;
    let report = build_status_report(store_root)?;
    let linked_targets = report.targets.iter().filter(|target| target.linked).count();
    let has_user_assets = store_has_user_assets(&report, &config);
    let pending_approvals = report.resolution.pending_approval_skills.len();
    let (state, message, command) = if let Some(message) = next_health_attention_message(&report) {
        (
            NextActionState::NeedsAttention,
            message,
            Some(
                dirty_source_inspect_command(&report)
                    .unwrap_or_else(|| store::dalo_command(store_root, "status")),
            ),
        )
    } else if linked_targets == 0 {
        (
            NextActionState::NoTarget,
            if !report.assistant.delivered_paths.is_empty() {
                "The Dalo skill is available in your agent. Link a target to manage additional skills.".to_owned()
            } else {
                "Link a target so Dalo knows where to link skills.".to_owned()
            },
            Some(store::dalo_command(store_root, "target detect")),
        )
    } else if !has_user_assets {
        let local_skills_dir = StorePaths::new(store_root.to_path_buf()).local_skills_dir;
        (
            NextActionState::NoSkills,
            format!(
                "No skills are available yet; add a team source, create one in {}, or adopt an existing skill.",
                local_skills_dir.display()
            ),
            Some(store::dalo_command(
                store_root,
                "source add <id> <git-url-or-path>",
            )),
        )
    } else if let Some(skill) = report.resolution.pending_approval_skills.first() {
        let (message, command) = pending_approval_step(&report, &skill.source_ref, "");
        (
            NextActionState::PendingApproval,
            message,
            Some(store::dalo_command(store_root, &command)),
        )
    } else if let Some(message) = next_blocker_attention_message(&report) {
        (
            NextActionState::NeedsAttention,
            message,
            Some(store::dalo_command(store_root, "status")),
        )
    } else if report
        .materialization
        .iter()
        .any(|operation| operation.status == MaterializeOperationStatus::Planned)
    {
        (
            NextActionState::SyncNeeded,
            "Skill links in your agent folders need a sync.".to_owned(),
            Some(store::dalo_command(store_root, "sync")),
        )
    } else if !report.lock.drift.is_empty() {
        (
            NextActionState::SyncNeeded,
            "The live skill set changed since the last synchronization.".to_owned(),
            Some(store::dalo_command(store_root, "sync")),
        )
    } else if refreshable_instruction_drift(&report) {
        (
            NextActionState::SyncNeeded,
            "An instruction pack changed since its blocks were rendered.".to_owned(),
            Some(store::dalo_command(store_root, "sync")),
        )
    } else {
        (
            NextActionState::Synced,
            "All configured skills are synchronized.".to_owned(),
            None,
        )
    };

    Ok(NextActionReport {
        store: report.store,
        initialized: true,
        linked_targets,
        sources: report.sources.len(),
        active_skills: report.resolution.active_skills.len(),
        pending_approvals,
        state,
        message,
        command,
    })
}

/// Build compact next-step guidance for a project-scoped installation.
#[must_use = "the next action should be rendered or inspected"]
pub fn build_project_next_action_report(
    project_root: &Path,
    store_root: &Path,
    manifest: &crate::project::Manifest,
) -> DaloResult<NextActionReport> {
    let paths = StorePaths::new(store_root.to_path_buf());
    let scope = store::CommandScope::Project {
        project_root: project_root.to_path_buf(),
    };
    if !paths.config_file.exists() {
        let message = if manifest.sources.is_empty() {
            "Add pinned sources to dalo-project.toml, or run install to initialize the project store."
                .to_owned()
        } else {
            "Install this project's declared skills into its local store and targets.".to_owned()
        };
        return Ok(NextActionReport {
            store: store_root.to_path_buf(),
            initialized: false,
            linked_targets: manifest.targets.len(),
            sources: manifest.sources.len(),
            active_skills: 0,
            pending_approvals: 0,
            state: NextActionState::Uninitialized,
            message,
            command: Some(scope.command("install")),
        });
    }

    let report = build_status_report(store_root)?;
    let linked_targets = report.targets.iter().filter(|target| target.linked).count();
    let sources_with_skills = report.sources.iter().any(|source| source.skill_count > 0);
    let pending_approvals = report.resolution.pending_approval_skills.len();
    let (state, message, command) = if let Some(message) = next_health_attention_message(&report) {
        (
            NextActionState::NeedsAttention,
            message,
            Some(dirty_source_inspect_command(&report).unwrap_or_else(|| scope.command("status"))),
        )
    } else if linked_targets == 0 {
        (
            NextActionState::NoTarget,
            "Add at least one target in dalo-project.toml, then run install.".to_owned(),
            Some(scope.command("install")),
        )
    } else if let Some(skill) = report.resolution.pending_approval_skills.first() {
        let (message, command) =
            pending_approval_step(&report, &skill.source_ref, " in this project");
        (
            NextActionState::PendingApproval,
            message,
            Some(scope.command(&command)),
        )
    } else if let Some(message) = next_blocker_attention_message(&report) {
        (
            NextActionState::NeedsAttention,
            message,
            Some(scope.command("status")),
        )
    } else if !sources_with_skills && manifest.sources.is_empty() {
        (
            NextActionState::NoSkills,
            "No project skills are declared yet; add a pinned source to dalo-project.toml."
                .to_owned(),
            Some(scope.command("project add <id> <git-url-or-path> --skill <skill>")),
        )
    } else if report
        .materialization
        .iter()
        .any(|operation| operation.status == MaterializeOperationStatus::Planned)
    {
        (
            NextActionState::SyncNeeded,
            "Project skill links need to be installed.".to_owned(),
            Some(scope.command("install")),
        )
    } else if !report.lock.drift.is_empty() {
        (
            NextActionState::SyncNeeded,
            "The declared project skill set changed since the last install.".to_owned(),
            Some(scope.command("install")),
        )
    } else if refreshable_instruction_drift(&report) {
        (
            NextActionState::SyncNeeded,
            "An instruction pack changed since its blocks were rendered.".to_owned(),
            Some(scope.command("install")),
        )
    } else {
        (
            NextActionState::Synced,
            "All declared project skills are installed.".to_owned(),
            None,
        )
    };

    Ok(NextActionReport {
        store: report.store,
        initialized: true,
        linked_targets,
        sources: report.sources.len(),
        active_skills: report.resolution.active_skills.len(),
        pending_approvals,
        state,
        message,
        command,
    })
}

fn store_has_user_assets(report: &StatusReport, config: &crate::config::UserConfig) -> bool {
    let bundled_local_dalo = matches!(
        report.assistant.state,
        crate::assistant::AssistantState::Current
            | crate::assistant::AssistantState::UpdateAvailable
    );
    let has_user_skills = report.sources.iter().any(|source| {
        if source.kind == SourceKind::Local && bundled_local_dalo {
            source.skill_count > 1
        } else {
            source.skill_count > 0
        }
    });
    if has_user_skills {
        return true;
    }
    if report
        .sources
        .iter()
        .any(|source| source.agent_count > 0 || source.plugin_count > 0)
    {
        return true;
    }
    if !report.instruction_packs.is_empty() || !config.instructions.global.is_empty() {
        return true;
    }
    config.sources.iter().any(|source| {
        source.enabled
            && crate::source::scoped_source_root(&source.path, source.subpath.as_deref()).is_ok_and(
                |root| !crate::source::scan_non_skill_stack_assets(&root, 0, 0).is_empty(),
            )
    })
}

/// The command that inspects the one dirty source, so `next` names it
/// directly instead of the `status` report that prints it. Several dirty
/// sources still go through `status`.
fn dirty_source_inspect_command(report: &StatusReport) -> Option<String> {
    let [source_id] = report.dirty_sources.as_slice() else {
        return None;
    };
    let source = report
        .sources
        .iter()
        .find(|source| &source.id == source_id)?;
    Some(format!(
        "git -C {} status",
        crate::error::shell_quote_path(&source.path)
    ))
}

/// Whether a maintained block only waits for sync to pick up a changed pack.
fn refreshable_instruction_drift(report: &StatusReport) -> bool {
    report.instruction_block_drifts.iter().any(|drift| {
        drift.refreshable
            && !report
                .orphaned_instruction_blocks
                .iter()
                .any(|orphan| orphan.matches_drift(drift))
    })
}

fn next_health_attention_message(report: &StatusReport) -> Option<String> {
    if !report.dirty_sources.is_empty() {
        return Some(if report.dirty_sources.len() == 1 {
            format!(
                "Source `{}` has local changes that will block the next sync; inspect them, then commit or discard them.",
                report.dirty_sources[0]
            )
        } else {
            format!(
                "Sources {} have local changes that will block the next sync; review their detailed status.",
                report
                    .dirty_sources
                    .iter()
                    .map(|source| format!("`{source}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
    }
    if !report.dirty_check_failures.is_empty() {
        let ids = report
            .dirty_check_failures
            .iter()
            .map(|failure| failure.source_id.as_str())
            .collect::<Vec<_>>();
        return Some(if ids.len() == 1 {
            format!(
                "Source `{}` could not be checked for local changes, so the next sync may skip refreshing it and report it as degraded; run `git status` in its checkout to see why.",
                ids[0]
            )
        } else {
            format!(
                "Sources {} could not be checked for local changes, so the next sync may skip refreshing them and report them as degraded; run `git status` in their checkouts to see why.",
                ids.iter()
                    .map(|source| format!("`{source}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
    }
    let source_errors = report
        .sources
        .iter()
        .filter(|source| source.error.is_some())
        .map(|source| source.id.as_str())
        .collect::<Vec<_>>();
    if !source_errors.is_empty() {
        return Some(if source_errors.len() == 1 {
            format!(
                "Source `{}` could not be inspected; review its detailed status.",
                source_errors[0]
            )
        } else {
            format!(
                "Sources {} could not be inspected; review their detailed status.",
                source_errors
                    .iter()
                    .map(|source| format!("`{source}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
    }

    if !report.inventory_warnings.is_empty() {
        let source_paths = report
            .sources
            .iter()
            .map(|source| (source.id.clone(), source.path.clone()))
            .collect::<Vec<_>>();
        let warning_sources =
            inventory_warning_source_ids(&source_paths, &report.inventory_warnings);
        return Some(match warning_sources.as_slice() {
            [source] => format!(
                "Source `{source}` has inventory warnings; review its detailed status before synchronizing."
            ),
            [] => "The source inventory has warnings; review detailed status before synchronizing."
                .to_owned(),
            sources => format!(
                "Sources {} have inventory warnings; review their detailed status before synchronizing.",
                sources
                    .iter()
                    .map(|source| format!("`{source}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }

    if !report.agent_inventory_warnings.is_empty() {
        return Some(
            "The agent inventory has warnings; review detailed status before synchronizing."
                .to_owned(),
        );
    }
    if !report.plugin_inventory_warnings.is_empty() {
        return Some(
            "The plugin inventory has warnings; review detailed status before synchronizing."
                .to_owned(),
        );
    }
    if report.unmanaged_skills.iter().any(|skill| !skill.protected) {
        return Some(
            "Linked targets contain unmanaged skills; review detailed status before synchronizing."
                .to_owned(),
        );
    }
    let blocking_drifts = report
        .instruction_block_drifts
        .iter()
        .zip(&report.instruction_drift_recoveries)
        .filter(|(_, recovery)| recovery.blocks_sync)
        .collect::<Vec<_>>();
    match blocking_drifts.as_slice() {
        [] => {}
        [(drift, recovery)] => {
            return Some(format!(
                "Instruction pack `{}:{}` in {}: {}; review detailed status.",
                drift.source_id,
                drift.pack_id,
                compact_human_path(&drift.target),
                recovery.problem
            ));
        }
        drifts => {
            return Some(format!(
                "{} managed instruction blocks need a decision before the next sync ({}); review detailed status.",
                drifts.len(),
                drifts
                    .iter()
                    .map(|(drift, _)| format!("`{}:{}`", drift.source_id, drift.pack_id))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    match report.orphaned_instruction_blocks.as_slice() {
        [] => {}
        [orphan] => {
            return Some(format!(
                "Instruction pack `{}:{}` in {} is orphaned: its target left config.toml, so sync leaves the block in place and no longer refreshes it; review detailed status.",
                orphan.source_id,
                orphan.pack_id,
                compact_human_path(&orphan.target)
            ));
        }
        orphans => {
            return Some(format!(
                "{} instruction blocks are orphaned: their targets left config.toml, so sync leaves them in place and no longer refreshes them ({}); review detailed status.",
                orphans.len(),
                orphans
                    .iter()
                    .map(|orphan| format!("`{}:{}`", orphan.source_id, orphan.pack_id))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    if autosync_needs_attention(&report.autosync) {
        return Some(
            "Scheduled synchronization is unhealthy; review its detailed status.".to_owned(),
        );
    }

    None
}

fn next_blocker_attention_message(report: &StatusReport) -> Option<String> {
    if !report.blocking_audits.is_empty()
        || !report.audit_failures.is_empty()
        || report
            .materialization
            .iter()
            .any(|operation| operation.status == MaterializeOperationStatus::Blocked)
        || report
            .resolution
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.requires_review())
        || report
            .plugins
            .plugins
            .iter()
            .any(|plugin| plugin.state == crate::plugin::PluginState::Blocked)
    {
        return Some(
            "The store has a blocker; inspect its detailed status before changing it.".to_owned(),
        );
    }
    None
}

fn inventory_warning_source_ids(
    sources: &[(String, PathBuf)],
    warnings: &[InventoryWarning],
) -> Vec<String> {
    let mut source_ids = std::collections::BTreeSet::new();
    for warning in warnings {
        let matches = sources
            .iter()
            .filter(|(_, path)| warning.path.starts_with(path))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [source_id] => {
                source_ids.insert((*source_id).clone());
            }
            [] => {}
            _ => return Vec::new(),
        }
    }
    source_ids.into_iter().collect()
}

fn autosync_needs_attention(status: &AutosyncStatusReport) -> bool {
    status.scheduler_error.is_some()
        || (status.configured && !status.installed)
        || (status.installed
            && (!status.configured
                || !status.enabled
                || status
                    .executable
                    .as_ref()
                    .is_some_and(|path| !crate::autosync::executable_available(path))))
        || (status.installed
            && status.last_run.as_ref().is_some_and(|run| {
                run.outcome == crate::autosync::AutosyncRunOutcome::Blocked
                    || crate::autosync::running_run_is_stale(
                        run,
                        status.schedule,
                        crate::store::now_unix(),
                    )
            }))
}

fn suppress_initial_local_source_drift(
    previous_lock: &lockfile::UserLock,
    drift: &mut Vec<LockDrift>,
) {
    if previous_lock.sources.is_empty()
        && previous_lock.active_skills.is_empty()
        && previous_lock.pending_approval_skills.is_empty()
        && previous_lock.unlinked_skills.is_empty()
        && previous_lock.target_materializations.is_empty()
    {
        drift.retain(|entry| {
            !(entry.code == LockDriftCode::SourceAdded && entry.subject == "local")
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HumanPathRoot {
    path: PathBuf,
    label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HumanTargetRoot {
    path: PathBuf,
    label: String,
}

/// Invocation-local path labels for human output.
///
/// The context is deliberately independent of terminal detection and width so
/// redirected output stays identical to interactive output. Structured reports
/// keep their original absolute paths; only their human renderer uses labels.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HumanPathContext {
    roots: Vec<HumanPathRoot>,
    targets: Vec<HumanTargetRoot>,
    home: Option<PathBuf>,
}

impl HumanPathContext {
    fn home_only() -> Self {
        Self {
            roots: Vec::new(),
            targets: Vec::new(),
            home: std::env::var_os("HOME").map(PathBuf::from),
        }
    }

    fn store_only(store: &Path) -> Self {
        Self::from_targets(store, std::iter::empty::<(PathBuf, Vec<String>)>())
    }

    fn for_resolve_list(store: &Path) -> Self {
        let paths = StorePaths::new(store.to_path_buf());
        let targets = store::read_state(&paths).map_or_else(
            |_| Vec::new(),
            |state| {
                state
                    .targets
                    .into_iter()
                    .map(|target| (target.path, vec![target.id]))
                    .collect()
            },
        );
        Self::from_targets(store, targets)
    }

    fn for_status(report: &StatusReport) -> Self {
        let mut targets = BTreeMap::<PathBuf, BTreeSet<String>>::new();
        for target in &report.targets {
            targets
                .entry(store::comparable_path(&target.path))
                .or_default()
                .insert(target.id.clone());
        }
        for delivery in &report.deliveries {
            if let Some(root) = delivery.link_path.parent() {
                targets
                    .entry(store::comparable_path(root))
                    .or_default()
                    .extend(delivery.target_ids.iter().cloned());
            }
        }
        for operation in &report.materialization {
            if let Some(root) = operation.link_path.parent() {
                targets.entry(store::comparable_path(root)).or_default();
            }
        }
        Self::from_targets(
            &report.store,
            targets
                .into_iter()
                .map(|(path, identities)| (path, identities.into_iter().collect())),
        )
    }

    fn for_sync(report: &SyncReport) -> Self {
        let mut targets = BTreeMap::<PathBuf, BTreeSet<String>>::new();
        for delivery in &report.deliveries {
            if let Some(root) = delivery.link_path.parent() {
                targets
                    .entry(store::comparable_path(root))
                    .or_default()
                    .extend(delivery.target_ids.iter().cloned());
            }
        }
        for operation in &report.operations {
            if let Some(root) = operation.link_path.parent() {
                targets.entry(store::comparable_path(root)).or_default();
            }
        }
        let targets = targets
            .into_iter()
            .map(|(path, identities)| (path, identities.into_iter().collect()));
        Self::from_targets(&report.store, targets)
    }

    fn for_doctor(report: &DoctorReport) -> Self {
        let paths = StorePaths::new(report.store.clone());
        let targets = store::read_state(&paths).map_or_else(
            |_| Vec::new(),
            |state| {
                state
                    .targets
                    .into_iter()
                    .map(|target| (target.path, vec![target.id]))
                    .collect()
            },
        );
        Self::from_targets(&report.store, targets)
    }

    fn from_targets(
        store: &Path,
        targets: impl IntoIterator<Item = (PathBuf, Vec<String>)>,
    ) -> Self {
        Self::from_targets_and_home(store, targets, std::env::var_os("HOME").map(PathBuf::from))
    }

    fn from_targets_and_home(
        store: &Path,
        targets: impl IntoIterator<Item = (PathBuf, Vec<String>)>,
        home: Option<PathBuf>,
    ) -> Self {
        let mut grouped = BTreeMap::<PathBuf, BTreeSet<String>>::new();
        for (path, identities) in targets {
            grouped.entry(path).or_default().extend(identities);
        }

        // A root without a target ID, such as one a sync cleans up after
        // `target unlink`, gets no label: its home-compacted path says which
        // agent folder it is, and an invented `target[path-N]` would not.
        let targets = grouped
            .into_iter()
            .filter(|(_, identities)| !identities.is_empty())
            .map(|(path, identities)| {
                let identities = identities
                    .iter()
                    .map(|identity| terminal_safe_text(identity))
                    .collect::<Vec<_>>()
                    .join("+");
                HumanTargetRoot {
                    path,
                    label: format!("target[{identities}]"),
                }
            })
            .collect::<Vec<_>>();

        let mut root_labels = BTreeMap::<PathBuf, BTreeSet<String>>::new();
        for root in [store.to_path_buf(), store::comparable_path(store)] {
            root_labels
                .entry(root)
                .or_default()
                .insert("store".to_owned());
        }
        for target in &targets {
            for root in [target.path.clone(), store::comparable_path(&target.path)] {
                root_labels
                    .entry(root)
                    .or_default()
                    .insert(target.label.clone());
            }
        }
        let mut roots = root_labels
            .into_iter()
            .map(|(path, labels)| HumanPathRoot {
                path,
                label: labels.into_iter().collect::<Vec<_>>().join("+"),
            })
            .collect::<Vec<_>>();
        roots.sort_by(|left, right| {
            right
                .path
                .components()
                .count()
                .cmp(&left.path.components().count())
                .then_with(|| left.path.cmp(&right.path))
        });

        Self {
            roots,
            targets,
            home,
        }
    }

    fn path(&self, path: &Path) -> String {
        for root in &self.roots {
            if let Ok(relative) = path.strip_prefix(&root.path) {
                return labeled_path(&root.label, relative);
            }
        }
        // Resolve symlinked ancestors such as a macOS `/var` home, but never
        // the path itself: a target link must not render as the store path it
        // points at.
        let comparable = comparable_location(path);
        for root in &self.roots {
            if let Ok(relative) = comparable.strip_prefix(store::comparable_path(&root.path)) {
                return labeled_path(&root.label, relative);
            }
        }
        self.root(path)
    }

    fn root(&self, path: &Path) -> String {
        if let Some(home) = &self.home
            && let Ok(relative) = path.strip_prefix(home)
        {
            if relative.as_os_str().is_empty() {
                return "~".to_owned();
            }
            return format!("~/{}", terminal_safe_path(relative));
        }
        if let Some(home) = &self.home
            && let Ok(relative) =
                comparable_location(path).strip_prefix(store::comparable_path(home))
        {
            if relative.as_os_str().is_empty() {
                return "~".to_owned();
            }
            return format!("~/{}", terminal_safe_path(relative));
        }
        terminal_safe_path(path)
    }

    fn text(&self, value: &str) -> String {
        let safe = terminal_safe_text(value);
        // Preserve exact real paths inside backtick-quoted runnable commands
        // (such as `git -C '/path/...' status` or `dalo --store '/path' ...`)
        // while still compacting prose paths to `store:/...` and `~/...`.
        let mut out = String::with_capacity(safe.len());
        let mut rest = safe.as_str();
        while let Some(open) = rest.find('`') {
            out.push_str(&self.compact_prose(&rest[..open]));
            let after_open = &rest[open + 1..];
            if let Some(close) = after_open.find('`') {
                let inside = &after_open[..close];
                out.push('`');
                if is_runnable_command_span(inside) {
                    out.push_str(inside);
                } else {
                    out.push_str(&self.compact_prose(inside));
                }
                out.push('`');
                rest = &after_open[close + 1..];
            } else {
                out.push('`');
                out.push_str(&self.compact_prose(after_open));
                return out;
            }
        }
        out.push_str(&self.compact_prose(rest));
        out
    }

    fn compact_prose(&self, value: &str) -> String {
        let mut rendered = value.to_owned();
        for root in &self.roots {
            let root_path = terminal_safe_path(&root.path);
            let label = format!("{}:", root.label);
            // A bare `store:` names nothing, so the store root itself keeps
            // its (home-compacted) path; paths below it use the label.
            if root.label == "store" {
                rendered = replace_path_root_children(&rendered, &root_path, &label);
            } else {
                rendered = replace_path_root(&rendered, &root_path, &label);
            }
        }
        if let Some(home) = &self.home {
            rendered = replace_path_root(&rendered, &terminal_safe_path(home), "~");
            rendered = replace_path_root(
                &rendered,
                &terminal_safe_path(&store::comparable_path(home)),
                "~",
            );
        }
        rendered
    }

    fn target_roots(&self) -> &[HumanTargetRoot] {
        &self.targets
    }
}

/// Render a human-facing path with the current user's home directory compacted.
#[must_use]
pub fn compact_human_path(path: &Path) -> String {
    HumanPathContext::home_only().path(path)
}

fn is_runnable_command_span(span: &str) -> bool {
    let trimmed = span.trim_start();
    trimmed.starts_with("git ")
        || trimmed.starts_with("dalo ")
        || trimmed.starts_with("$EDITOR ")
        || trimmed.starts_with("rm ")
        || trimmed.starts_with("mv ")
        || trimmed.starts_with("cp ")
        // A harness command for another configuration directory.
        || trimmed.starts_with("CLAUDE_CONFIG_DIR=")
        || trimmed.starts_with("CODEX_HOME=")
}

/// Render human-facing text with the current user's home directory compacted.
#[must_use]
pub fn compact_human_text(value: &str) -> String {
    HumanPathContext::home_only().text(value)
}

/// Render human-facing text with store and home paths compacted.
#[must_use]
pub fn compact_store_text(store: &Path, value: &str) -> String {
    HumanPathContext::store_only(store).text(value)
}

/// Render a human-facing path with the store and home paths compacted.
#[must_use]
pub fn compact_store_path(store: &Path, path: &Path) -> String {
    HumanPathContext::store_only(store).path(path)
}

/// A comparable form of `path` that resolves its ancestors but not its last
/// component, so a link is rendered where it lives rather than where it points.
fn comparable_location(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            store::comparable_path(parent).join(name)
        }
        _ => store::comparable_path(path),
    }
}

fn labeled_path(label: &str, relative: &Path) -> String {
    if relative.as_os_str().is_empty() {
        format!("{label}:/")
    } else {
        format!("{label}:/{}", terminal_safe_path(relative))
    }
}

fn replace_path_root(value: &str, root: &str, replacement: &str) -> String {
    replace_path_root_matching(value, root, replacement, true)
}

/// Like [`replace_path_root`], but leaves the root itself as it is and only
/// replaces it as the prefix of a path below it.
fn replace_path_root_children(value: &str, root: &str, replacement: &str) -> String {
    replace_path_root_matching(value, root, replacement, false)
}

fn replace_path_root_matching(
    value: &str,
    root: &str,
    replacement: &str,
    include_root: bool,
) -> String {
    if root.is_empty() {
        return value.to_owned();
    }
    let mut rendered = String::with_capacity(value.len());
    let mut previous_end = 0;
    for (index, _) in value.match_indices(root) {
        let after_index = index + root.len();
        let after = &value[after_index..];
        rendered.push_str(&value[previous_end..index]);
        let starts_at_boundary = index == 0
            || value[..index].chars().next_back().is_some_and(|character| {
                character.is_whitespace()
                    || matches!(character, '`' | '\'' | '"' | '(' | '[' | '{' | '=' | ':')
            });
        if starts_at_boundary && ((include_root && after.is_empty()) || after.starts_with('/')) {
            rendered.push_str(replacement);
        } else {
            rendered.push_str(root);
        }
        previous_end = after_index;
    }
    rendered.push_str(&value[previous_end..]);
    rendered
}

/// Print a human-readable init report.
pub fn print_init_report(report: &InitReport, next: Option<&NextActionReport>) {
    let paths = HumanPathContext::store_only(&report.store);
    println!("dalo store: {}", paths.root(&report.store));

    for operation in &report.operations {
        let status = format!("{:<8}", operation.status.as_str());
        println!(
            "{} {:<12} {}",
            term::operation_status(&status),
            operation.action.as_str(),
            paths.path(&operation.path)
        );
    }
    println!();

    let state_repaired = report.operations.iter().any(|operation| {
        operation
            .path
            .file_name()
            .is_some_and(|name| name == "state.toml")
            && operation.status == store::InitOperationStatus::Repaired
    });
    if state_repaired {
        println!("WARNING: state.toml was unreadable and was reset to empty state.");
        println!("A state.toml.corrupt-* backup was saved beside it.");
        println!("Restore target registrations, owned links, and protected slots before syncing.");
    }

    if !report.validation_warnings.is_empty() {
        println!("Store needs attention:");
        for warning in &report.validation_warnings {
            println!(
                "  warning {}: {}",
                paths.path(&warning.path),
                paths.text(&warning.message)
            );
        }
        println!("Fix the files above before using dalo.");
        return;
    }

    if state_repaired {
        return;
    }

    println!("Store ready.");
    let created_config = report.operations.iter().any(|operation| {
        operation
            .path
            .file_name()
            .is_some_and(|name| name == "config.toml")
            && operation.status == store::InitOperationStatus::Created
    });
    if created_config {
        println!("Next steps:");
        println!(
            "  1. {}",
            store::dalo_command(
                &report.store,
                &format!("target link <{}> [path]", crate::target::LINK_HINT_TARGETS)
            )
        );
        let local_skills_dir = StorePaths::new(report.store.clone()).local_skills_dir;
        println!("  2. Choose a skill path:");
        println!(
            "     team:     {}",
            store::dalo_command(&report.store, "source add <id> <git-url-or-path>")
        );
        println!(
            "     local:    create {}/<name>/SKILL.md",
            local_skills_dir.display()
        );
        println!(
            "     existing: {}",
            store::dalo_command(&report.store, "adopt <skill>")
        );
        println!("  3. {}", store::dalo_command(&report.store, "sync"));
    } else if let Some(next) = next {
        println!();
        print_next_action_report(next);
    }
}

/// Print a compact, state-aware entry-point report.
pub fn print_next_action_report(report: &NextActionReport) {
    let mut stdout = std::io::stdout().lock();
    let _ = write_next_action_report(&mut stdout, report);
}

/// Write a compact, state-aware entry-point report to `writer`.
pub fn write_next_action_report(
    writer: &mut impl std::io::Write,
    report: &NextActionReport,
) -> std::io::Result<()> {
    let paths = HumanPathContext::store_only(&report.store);
    writeln!(writer, "Dalo")?;
    writeln!(writer, "  store: {}", paths.root(&report.store))?;
    writeln!(
        writer,
        "  initialized: {}",
        if report.initialized { "yes" } else { "no" }
    )?;
    writeln!(writer, "  linked targets: {}", report.linked_targets)?;
    writeln!(writer, "  sources: {}", report.sources)?;
    writeln!(writer, "  active skills: {}", report.active_skills)?;
    writeln!(writer, "  pending approvals: {}", report.pending_approvals)?;
    writeln!(writer)?;
    if let Some(command) = &report.command {
        // A store path with a newline or an escape sequence cannot forge
        // lines: such a command is left out, while the JSON keeps it.
        let command = term::printable_command(command).unwrap_or(term::UNPRINTABLE_COMMAND);
        writeln!(writer, "{}: {command}", term::next_label("Next"))?;
        writeln!(writer, "  {}", paths.text(&report.message))?;
    } else if report.state != NextActionState::Synced {
        writeln!(
            writer,
            "{}: {}",
            term::next_label("Next"),
            term::UNPRINTABLE_COMMAND
        )?;
        writeln!(writer, "  {}", paths.text(&report.message))?;
    } else {
        writeln!(writer, "All synced ✓")?;
        writeln!(writer, "  {}", paths.text(&report.message))?;
    }
    Ok(())
}

/// Print local approval records and persisted risk acceptances.
pub fn print_approval_list(report: &ApprovalListReport) {
    if report.approvals.is_empty() {
        println!("no approvals recorded");
    } else {
        for approval in &report.approvals {
            println!(
                "{} {}",
                term::terminal_safe_text(&approval.scope),
                term::terminal_safe_text(&approval.value)
            );
            match approval.granted_at_unix {
                Some(granted_at_unix) => {
                    println!("  granted at: {}", format_unix_utc(granted_at_unix));
                }
                None => println!("  grant date unavailable (legacy record)"),
            }
        }
    }

    if !report.accepted_risks.is_empty() {
        println!();
        println!("accepted-risk audits:");
        for acceptance in &report.accepted_risks {
            print_accepted_risk_summary(acceptance);
        }
        println!();
    }

    if !report.accepted_risks.is_empty()
        || report
            .approvals
            .iter()
            .any(|approval| approval.value.contains("@sha256:"))
    {
        println!(
            "legend: @sha256:... binds an approval to an exact reviewed contract or recipe hash"
        );
        println!(
            "accepted-risk scope bindings cover the exact content, audit engines, coverage, and findings"
        );
    }
}

fn print_accepted_risk_summary(acceptance: &AcceptedRiskSummary) {
    let state = if acceptance.active {
        "active"
    } else {
        "inactive"
    };
    println!(
        "  {} ({state})",
        term::terminal_safe_text(&acceptance.source_ref),
    );
    println!(
        "    content hash: {}",
        term::terminal_safe_text(&acceptance.content_hash)
    );
    if let Some(candidate) = acceptance.candidate.as_ref() {
        println!(
            "    candidate: {}",
            term::terminal_safe_text(&candidate.commit)
        );
    }
    println!(
        "    accepted at: {}: {}",
        format_unix_utc(acceptance.accepted_at_unix),
        term::terminal_safe_text(&acceptance.reason)
    );
    println!(
        "    scope binding: {}",
        term::terminal_safe_text(&acceptance.scope_hash)
    );
    println!(
        "    run: {}",
        term::terminal_safe_text(&acceptance.audit_command)
    );
}

/// Print one approval mutation result.
pub fn print_approval_report(report: &ApprovalReport, store_root: &Path) {
    let verb = if report.dry_run && report.action != "unchanged" {
        "planned"
    } else {
        report.action.as_str()
    };
    let binding = report
        .approval_value
        .as_deref()
        .and_then(|value| crate::agent::split_approval_value(value).1)
        .map(|hash| format!(" (package sha256:{})", terminal_safe_text(hash)))
        .unwrap_or_default();
    println!("{verb} {} {}{binding}", report.scope, report.value);
    print_approval_next_step(report, store_root);
}

/// Print a skill approval whose preflight was clean as one line, followed by
/// any short specification note. The full audit stays in `dalo audit`.
pub fn print_clean_skill_approval(report: &ApprovalReport, audit: &AuditReport, store_root: &Path) {
    let verb = match (report.dry_run, report.action.as_str()) {
        (_, "unchanged") => "already approved",
        (true, _) => "would approve",
        _ => "approved",
    };
    println!(
        "{verb} {} (checked, no findings)",
        terminal_safe_text(&report.value)
    );
    if let Some(note) = spec_note_line(store_root, audit) {
        println!("{note}");
    }
}

/// Print the sync hint that follows a skill approval change.
pub fn print_approval_next_step(report: &ApprovalReport, store_root: &Path) {
    if report.scope == "skill" && !report.dry_run && report.action != "unchanged" {
        let reason = if report.action == "revoked" {
            "to remove its links"
        } else {
            "to link it"
        };
        print_sync_next_step(store_root, reason);
    }
}

fn print_sync_next_step(store_root: &Path, reason: &str) {
    println!("{}", sync_next_step(store_root, reason));
}

/// The sync hint with its complete command escaped for the terminal: the
/// store path is user-controlled.
fn sync_next_step(store_root: &Path, reason: &str) -> String {
    format!(
        "next: {} {reason}",
        terminal_safe_text(&store::dalo_command(store_root, "sync"))
    )
}

/// Whether a preflight result can be reported as one line instead of the full
/// audit block.
///
/// That holds for a clean, complete deterministic result without findings, an
/// agent review, a risk acceptance, or declared release binaries. Specification
/// notes are informational, outside the verdict, and summarized separately.
#[must_use]
pub fn audit_is_quiet(report: &AuditReport) -> bool {
    report.status == AuditStatus::Clean
        && report.coverage == AuditCoverage::Complete
        && report.static_findings.is_empty()
        && report.agent_review.is_none()
        && report.risk_acceptance.is_none()
        && report.binaries.is_empty()
}

/// One short line for a report's informational specification findings.
fn spec_note_line(store_root: &Path, report: &AuditReport) -> Option<String> {
    let first = report.spec_findings.first()?;
    let count = report.spec_findings.len();
    let command = store::dalo_command(
        store_root,
        &format!(
            "audit -- {}",
            crate::error::shell_quote_argument(&report.source_ref)
        ),
    );
    Some(format!(
        "{count} spec {}: {}{} ({} shows {})",
        if count == 1 { "note" } else { "notes" },
        terminal_safe_text(&first.message),
        if count > 1 {
            format!("; {} more", count - 1)
        } else {
            String::new()
        },
        terminal_safe_text(&command),
        if count == 1 { "it" } else { "them" }
    ))
}

/// Print full audit blocks for results that need a look, and one line for
/// the clean rest, as `source add` and `source select` report their preflight.
fn print_preflight_results(audits: &[AuditReport], store_root: &Path) {
    for audit in audits.iter().filter(|audit| !audit_is_quiet(audit)) {
        print_audit_report(audit);
    }
    let quiet = audits
        .iter()
        .filter(|audit| audit_is_quiet(audit))
        .collect::<Vec<_>>();
    if quiet.is_empty() {
        return;
    }
    if quiet.len() == audits.len() {
        println!("{} checked, no findings", skill_count_phrase(quiet.len()));
    } else {
        println!(
            "{} more {} checked, no findings",
            quiet.len(),
            if quiet.len() == 1 { "skill" } else { "skills" }
        );
    }
    print_spec_notes(&quiet, store_root);
}

fn print_spec_notes(audits: &[&AuditReport], store_root: &Path) {
    for audit in audits {
        if let Some(note) = spec_note_line(store_root, audit) {
            println!("  {}: {note}", terminal_safe_text(&audit.source_ref));
        }
    }
}

fn skill_count_phrase(count: usize) -> String {
    format!("{count} {}", if count == 1 { "skill" } else { "skills" })
}

/// Print a human-readable layered skill security audit.
pub fn print_audit_report(report: &AuditReport) {
    for line in audit_report_lines(report) {
        println!("{line}");
    }
}

fn audit_report_lines(report: &AuditReport) -> Vec<String> {
    let mut lines = vec![
        format!("security audit: {}", terminal_safe_text(&report.source_ref)),
        format!(
            "  content hash: {}",
            terminal_safe_text(&report.content_hash)
        ),
        format!(
            "  coverage: {}",
            match report.coverage {
                AuditCoverage::Complete => "complete",
                AuditCoverage::Partial => "partial",
            }
        ),
        format!(
            "  result: {}{}",
            match report.status {
                AuditStatus::Clean => "clean",
                AuditStatus::Review => "review",
                AuditStatus::Blocked => "blocked",
            },
            report
                .max_severity
                .map_or_else(String::new, |severity| format!(
                    " (max {})",
                    severity.as_str()
                ))
        ),
    ];
    for finding in &report.static_findings {
        lines.push(audit_finding_line("static", finding));
    }
    if !report.spec_findings.is_empty() {
        lines.push(format!(
            "  spec: {} finding(s); informational, not part of the result",
            report.spec_findings.len()
        ));
        for finding in &report.spec_findings {
            // The rule id is the only stable handle for a specification finding.
            lines.push(audit_finding_line(&format!("spec {}", finding.id), finding));
        }
    }
    for binary in &report.binaries {
        let platforms = binary
            .platforms
            .iter()
            .map(|platform| terminal_safe_text(platform))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "  binary {}: {}@{} ({platforms}) contract sha256:{}",
            terminal_safe_text(&binary.identity),
            terminal_safe_text(&binary.repo),
            terminal_safe_text(&binary.tag),
            terminal_safe_text(&binary.contract_hash)
        ));
    }
    if let Some(review) = &report.agent_review {
        lines.push(format!(
            "  agent review: {} (isolation: {}; non-authoritative)",
            review.provider.as_str(),
            review.isolation.as_str()
        ));
        lines.push(format!(
            "    assessment: {}",
            terminal_safe_text(agent_review_assessment(
                &review.summary,
                review.findings.len()
            ))
        ));
        lines.push(format!(
            "    additional findings: {}",
            review.findings.len()
        ));
        for capability in &review.expected_capabilities {
            lines.push(format!(
                "    capability: {}",
                terminal_safe_text(capability)
            ));
        }
        for action in &review.expected_actions {
            lines.push(format!(
                "    expected action: {}",
                terminal_safe_text(action)
            ));
        }
        for behavior in &review.undeclared_behaviors {
            lines.push(format!("    undeclared: {}", terminal_safe_text(behavior)));
        }
        for finding in &review.findings {
            lines.push(audit_finding_line("agent", finding));
        }
        lines.push(format!("    note: {}", agent_review_disclaimer()));
    }
    if let Some(acceptance) = &report.risk_acceptance {
        lines.push(format!(
            "  risk accepted: {}",
            terminal_safe_text(&acceptance.reason)
        ));
    } else if report.status == AuditStatus::Blocked {
        lines.push("  installation policy: blocked until risk is explicitly accepted".to_owned());
    }
    lines.push(
        "  note: no findings means no known issue was detected; it is not a safety guarantee"
            .to_owned(),
    );
    lines
}

fn agent_review_disclaimer() -> &'static str {
    "this review can add findings but cannot approve content; no additional findings are not an endorsement"
}

fn agent_review_assessment(summary: &str, findings_len: usize) -> &str {
    if findings_len == 0 {
        "no additional findings reported by the agent reviewer"
    } else {
        summary
    }
}

fn audit_finding_line(layer: &str, finding: &crate::audit::AuditFinding) -> String {
    let location = finding.line.map_or_else(
        || terminal_safe_text(&finding.path),
        |line| format!("{}:{line}", terminal_safe_text(&finding.path)),
    );
    format!(
        "  {} {} {} [{}]: {}",
        layer,
        finding.severity.as_str(),
        location,
        terminal_safe_text(&finding.category),
        terminal_safe_text(&finding.message)
    )
}

fn should_print_hook_target(target: &crate::hook_sync::HookTargetReport) -> bool {
    !crate::hook_sync::is_human_output_inert(target)
}

fn should_print_resolution_diagnostic(
    resolution: &Resolution,
    diagnostic: &resolver::ResolutionDiagnostic,
) -> bool {
    resolution.pending_approval_skills.is_empty()
        || diagnostic.code != resolver::ResolutionDiagnosticCode::PendingApproval
}

/// How much detail `dalo status` prints.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusView {
    /// Include source provenance, empty counts, and an idle scheduler.
    pub all: bool,
}

/// One item that blocks or waits for the person running `status`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NeedsYouItem {
    /// What it is and why it needs attention.
    summary: String,
    /// Labeled, copyable commands that resolve it.
    commands: Vec<String>,
}

impl NeedsYouItem {
    fn run(summary: String, command: String) -> Self {
        Self {
            summary,
            commands: vec![format!("run: {command}")],
        }
    }
}

/// `review (local)` for a source-qualified skill or plugin reference.
fn source_ref_label(source_ref: &str) -> String {
    match source_ref.split_once(':') {
        Some((source, name)) => format!(
            "{} ({})",
            terminal_safe_text(name),
            terminal_safe_text(source)
        ),
        None => terminal_safe_text(source_ref),
    }
}

/// Drift the next sync simply records, grouped per subject with what changes.
fn waiting_for_sync_lines(drift: &[LockDrift]) -> Vec<(String, String)> {
    let mut lines: Vec<(String, String)> = Vec::new();
    for item in drift {
        let (subject, change) = match item.code {
            LockDriftCode::SourceAdded => (
                format!("{} (source)", terminal_safe_text(&item.subject)),
                "new source",
            ),
            LockDriftCode::SourceRemoved => (
                format!("{} (source)", terminal_safe_text(&item.subject)),
                "source removed",
            ),
            LockDriftCode::ActiveAdded => (source_ref_label(&item.subject), "new"),
            LockDriftCode::ActiveRemoved => (source_ref_label(&item.subject), "no longer active"),
            LockDriftCode::UnlinkedAdded => (source_ref_label(&item.subject), "now shadowed"),
            LockDriftCode::UnlinkedRemoved => {
                (source_ref_label(&item.subject), "no longer shadowed")
            }
            LockDriftCode::PendingApprovalAdded => {
                (source_ref_label(&item.subject), "waiting for approval")
            }
            LockDriftCode::PendingApprovalRemoved => (
                source_ref_label(&item.subject),
                "no longer waiting for approval",
            ),
            LockDriftCode::PluginAdded => {
                (format!("{} plugin", source_ref_label(&item.subject)), "new")
            }
            LockDriftCode::PluginRemoved => (
                format!("{} plugin", source_ref_label(&item.subject)),
                "removed",
            ),
            _ => (terminal_safe_text(&item.subject), "changed"),
        };
        if let Some((_, changes)) = lines.iter_mut().find(|(known, _)| *known == subject) {
            changes.push_str(", ");
            changes.push_str(change);
        } else {
            lines.push((subject, change.to_owned()));
        }
    }
    lines
}

/// Whether every drift item is one the next sync simply records.
#[must_use]
pub fn drift_awaits_sync(drift: &[LockDrift]) -> bool {
    !drift.is_empty() && drift.iter().all(|item| item.code.awaits_sync())
}

/// The drift items a person actually waits on a sync for.
///
/// A skill that newly waits for approval is waiting for approval, not for
/// sync: `needs you` and `pending approval` already list it with its approve
/// command, so it is left out of the waiting-for-sync count and section.
#[must_use]
pub fn waiting_for_sync_drift(drift: &[LockDrift]) -> Vec<LockDrift> {
    drift
        .iter()
        .filter(|item| item.code != LockDriftCode::PendingApprovalAdded)
        .cloned()
        .collect()
}

/// `1 skill`, `2 skills`, or `3 changes` waiting for the next sync.
#[must_use]
pub fn waiting_for_sync_phrase(drift: &[LockDrift]) -> String {
    let subjects = waiting_for_sync_lines(drift).len();
    let skills_only = drift.iter().all(|item| {
        matches!(
            item.code,
            LockDriftCode::ActiveAdded
                | LockDriftCode::ActiveRemoved
                | LockDriftCode::UnlinkedAdded
                | LockDriftCode::UnlinkedRemoved
                | LockDriftCode::PendingApprovalAdded
                | LockDriftCode::PendingApprovalRemoved
        )
    });
    let noun = match (skills_only, subjects == 1) {
        (true, true) => "skill",
        (true, false) => "skills",
        (false, true) => "change",
        (false, false) => "changes",
    };
    format!("{subjects} {noun} waiting for sync")
}

/// The command, without the `dalo` prefix, that moves a pending skill forward.
///
/// A plain approval fails while the skill's preflight blocks, so a known
/// blocking finding sends people to review it with `audit` first, as the
/// `source select` hint does.
fn pending_approval_command(blocking: &BTreeSet<String>, source_ref: &str) -> String {
    let quoted = crate::error::shell_quote_argument(source_ref);
    if blocking.contains(source_ref) {
        format!("audit -- {quoted}")
    } else {
        format!("approve skill -- {quoted}")
    }
}

/// The `next` message and command for a pending skill; `scope` qualifies
/// where it would be linked.
fn pending_approval_step(report: &StatusReport, source_ref: &str, scope: &str) -> (String, String) {
    let message = if report.pending_blocking_audits.contains(source_ref) {
        format!(
            "Review the blocking security findings of {source_ref} before deciding whether to approve it{scope}."
        )
    } else {
        format!("Approve {source_ref} before it can be linked{scope}.")
    };
    (
        message,
        pending_approval_command(&report.pending_blocking_audits, source_ref),
    )
}

/// Everything that blocks or waits, in the order a person would handle it.
fn needs_you_items(report: &StatusReport, paths: &HumanPathContext) -> Vec<NeedsYouItem> {
    let store = &report.store;
    let mut items = Vec::new();

    // The same condition makes `status --check` report active skills without
    // linked targets; a companion already delivered to agent folders counts.
    let undelivered = report.resolution.active_skills.iter().any(|skill| {
        !(skill.source_ref == "local:dalo"
            && report.assistant.state == crate::assistant::AssistantState::Current
            && !report.assistant.delivered_paths.is_empty())
    });
    if undelivered && !report.targets.iter().any(|target| target.linked) {
        items.push(NeedsYouItem::run(
            "no agent folder is linked yet, so active skills reach no agent".to_owned(),
            store::dalo_command(store, "target detect"),
        ));
    }

    for skill in &report.resolution.pending_approval_skills {
        let blocked = report.pending_blocking_audits.contains(&skill.source_ref);
        items.push(NeedsYouItem::run(
            format!(
                "{}: waiting for approval{}",
                source_ref_label(&skill.source_ref),
                if blocked {
                    "; review its blocking security findings first"
                } else {
                    ""
                }
            ),
            store::dalo_command(
                store,
                &pending_approval_command(&report.pending_blocking_audits, &skill.source_ref),
            ),
        ));
    }

    for pending in &report.stale_agent_approvals {
        items.push(NeedsYouItem::run(
            format!(
                "agent {}: {}",
                source_ref_label(&pending.source_ref),
                pending
                    .pending_reason
                    .explanation()
                    .unwrap_or("waiting for approval")
            ),
            store::dalo_command(store, &format!("approve agent {}", pending.source_ref)),
        ));
    }

    let conflicts = report
        .materialization
        .iter()
        .filter(|operation| is_unmanaged_entry_conflict(operation))
        .map(|operation| store::comparable_path(&operation.link_path))
        .collect::<BTreeSet<_>>();
    for skill in report
        .unmanaged_skills
        .iter()
        .filter(|skill| !skill.protected)
    {
        let occupant = unmanaged_occupant(&skill.path);
        let summary = if conflicts.contains(&store::comparable_path(&skill.path)) {
            occupant.description().to_owned()
        } else {
            "a folder Dalo does not manage".to_owned()
        };
        items.push(NeedsYouItem {
            summary: format!("{}: {summary}", paths.path(&skill.path)),
            commands: unmanaged_fix_lines(store, &skill.id, occupant),
        });
    }
    let listed_unmanaged = report
        .unmanaged_skills
        .iter()
        .map(|skill| store::comparable_path(&skill.path))
        .collect::<BTreeSet<_>>();
    for operation in report.materialization.iter().filter(|operation| {
        operation.status == MaterializeOperationStatus::Blocked
            && !listed_unmanaged.contains(&store::comparable_path(&operation.link_path))
            && !operation
                .reason
                .as_deref()
                .is_some_and(|reason| reason.starts_with("required closure blocked"))
    }) {
        let location = paths.path(&operation.link_path);
        if is_unmanaged_entry_conflict(operation) {
            // A folder or file that is not an unmanaged skill gets the same
            // way out `sync` prints. A skill folder the scan does not list has
            // no ID `resolve keep` accepts, so the inspection command remains.
            let occupant = unmanaged_occupant(&operation.link_path);
            let commands = if occupant == UnmanagedOccupant::Skill {
                vec![format!(
                    "run: {}",
                    store::dalo_command(store, "resolve list")
                )]
            } else {
                unmanaged_fix_lines(store, "", occupant)
            };
            items.push(NeedsYouItem {
                summary: format!("{location}: {}", occupant.description()),
                commands,
            });
            continue;
        }
        items.push(NeedsYouItem::run(
            format!(
                "{location}: {}",
                paths.text(operation.reason.as_deref().unwrap_or("blocked"))
            ),
            store::dalo_command(store, "resolve list"),
        ));
    }

    for blocked in &report.resolution.blocked_skills {
        items.push(NeedsYouItem {
            summary: format!(
                "{}: waits for `{}` ({})",
                source_ref_label(&blocked.skill.source_ref),
                terminal_safe_text(&blocked.requirement),
                resolver::closure_block_reason_name(blocked.reason)
            ),
            commands: Vec::new(),
        });
    }

    for source_ref in &report.blocking_audits {
        items.push(NeedsYouItem::run(
            format!(
                "{}: blocked by a security finding",
                source_ref_label(source_ref)
            ),
            store::dalo_command(
                store,
                &format!(
                    "audit -- {}",
                    crate::error::shell_quote_argument(source_ref)
                ),
            ),
        ));
    }
    for failure in &report.audit_failures {
        items.push(NeedsYouItem::run(
            format!(
                "{}: security audit could not finish",
                source_ref_label(&failure.source_ref)
            ),
            store::dalo_command(
                store,
                &format!(
                    "audit -- {}",
                    crate::error::shell_quote_argument(&failure.source_ref)
                ),
            ),
        ));
    }

    for source in report.sources.iter().filter(|source| {
        source.error.is_some()
            && !report
                .audit_failures
                .iter()
                .any(|failure| failure.source_id == source.id)
    }) {
        items.push(NeedsYouItem::run(
            format!(
                "{} (source): could not be inspected",
                terminal_safe_text(&source.id)
            ),
            store::dalo_command(store, "doctor"),
        ));
    }
    for catalog in &report.degraded_team_catalogs {
        items.push(NeedsYouItem::run(
            format!(
                "{} (team `{}` catalog `{}`): skill selectors do not resolve, so sync skips it and {}",
                terminal_safe_text(&catalog.source_id),
                terminal_safe_text(&catalog.team_id),
                terminal_safe_text(&catalog.catalog_id),
                if catalog.configured {
                    "keeps the previous selection"
                } else {
                    "does not add it"
                }
            ),
            store::dalo_command(store, "doctor"),
        ));
    }
    for source_id in &report.dirty_sources {
        if let Some(source) = report.sources.iter().find(|source| &source.id == source_id) {
            items.push(NeedsYouItem {
                summary: format!(
                    "{} (source): has local changes, which stop the next sync",
                    terminal_safe_text(source_id)
                ),
                commands: vec![format!(
                    "inspect: git -C {} status",
                    terminal_safe_text(&crate::error::shell_quote_path(&source.path))
                )],
            });
        }
    }

    for failure in &report.dirty_check_failures {
        if let Some(source) = report
            .sources
            .iter()
            .find(|source| source.id == failure.source_id)
        {
            items.push(NeedsYouItem {
                summary: format!(
                    "{} (source): could not be checked for local changes: {}",
                    terminal_safe_text(&failure.source_id),
                    terminal_safe_text(&failure.error)
                ),
                commands: vec![format!(
                    "inspect: git -C {} status",
                    terminal_safe_text(&crate::error::shell_quote_path(&source.path))
                )],
            });
        }
    }

    for (drift, recovery) in report
        .instruction_block_drifts
        .iter()
        .zip(&report.instruction_drift_recoveries)
    {
        // An orphan's drift is part of its recovery, listed once below.
        if report
            .orphaned_instruction_blocks
            .iter()
            .any(|orphan| orphan.matches_drift(drift))
        {
            continue;
        }
        items.push(NeedsYouItem {
            summary: format!(
                "{}:{} in {}: {}",
                terminal_safe_text(&drift.source_id),
                terminal_safe_text(&drift.pack_id),
                paths.path(&drift.target),
                recovery.problem
            ),
            commands: recovery.options.clone(),
        });
    }
    for orphan in &report.orphaned_instruction_blocks {
        let recovery =
            instructions::orphaned_block_recovery(&StorePaths::new(store.clone()), orphan);
        items.push(NeedsYouItem {
            summary: format!(
                "{}:{} in {}: {}",
                terminal_safe_text(&orphan.source_id),
                terminal_safe_text(&orphan.pack_id),
                paths.path(&orphan.target),
                recovery.problem
            ),
            commands: recovery.options,
        });
    }

    let waiting = waiting_for_sync_drift(&report.lock.drift);
    if drift_awaits_sync(&report.lock.drift) && !waiting.is_empty() {
        let subjects = waiting_for_sync_lines(&waiting);
        let summary = match subjects.as_slice() {
            [(subject, _)] => format!("{subject}: waiting for sync"),
            _ => {
                const NAMED: usize = 3;
                let mut names = subjects
                    .iter()
                    .take(NAMED)
                    .map(|(subject, _)| subject.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                if subjects.len() > NAMED {
                    names.push_str(&format!(", and {} more", subjects.len() - NAMED));
                }
                format!("{}: {names}", waiting_for_sync_phrase(&waiting))
            }
        };
        items.push(NeedsYouItem::run(
            summary,
            store::dalo_command(store, "sync"),
        ));
    }
    items
}

fn print_needs_you(items: &[NeedsYouItem]) {
    if items.is_empty() {
        return;
    }
    println!("needs you:");
    for item in items {
        println!("  {}", item.summary);
        for command in &item.commands {
            println!("    {}", terminal_safe_text(command));
        }
    }
}

/// Print a human-readable status report.
///
/// `needs you` leads with every item that blocks or waits and its command, so
/// the first lines answer what needs attention. The sections below keep the
/// detail; `view.all` adds source provenance, empty counts, and an idle
/// scheduler. JSON output is unaffected.
pub fn print_status_report(report: &StatusReport, view: StatusView) {
    let paths = HumanPathContext::for_status(report);
    println!("dalo store: {}", paths.root(&report.store));
    print_needs_you(&needs_you_items(report, &paths));
    let unmanaged_conflicts = report
        .materialization
        .iter()
        .filter(|operation| is_unmanaged_entry_conflict(operation))
        .map(|operation| operation.link_path.as_path())
        .collect::<BTreeSet<_>>();
    print_delivery_reports(&report.deliveries, &paths, &unmanaged_conflicts);
    if !report.tools.tools.is_empty() {
        println!("local tools (inert inventory):");
        for tool in &report.tools.tools {
            println!(
                "  {} state={} contract=sha256:{}",
                terminal_safe_text(&tool.tool.source_ref),
                tool.state,
                terminal_safe_text(&tool.tool.contract_hash)
            );
            println!("    {}", terminal_safe_text(&tool.diagnostic));
        }
    }
    if !report.hooks.hooks.is_empty() {
        println!("portable hooks (inert until sync):");
        for hook in &report.hooks.hooks {
            println!(
                "  {} state={} tool_state={} contract=sha256:{}",
                terminal_safe_text(&hook.hook.source_ref),
                hook.state,
                hook.tool_state,
                terminal_safe_text(&hook.hook.contract_hash)
            );
            println!("    {}", terminal_safe_text(&hook.diagnostic));
        }
    }
    for target in &report.plugin_targets {
        let projection_hash = if target.projection_hash.is_empty() {
            "-".to_owned()
        } else {
            terminal_safe_text(&target.projection_hash)
        };
        println!(
            "native plugin {} {}: state={} path={} hash={} ({})",
            terminal_safe_text(&target.target),
            terminal_safe_text(&target.plugin),
            target.state,
            paths.path(&target.path),
            projection_hash,
            terminal_safe_text(&target.diagnostic)
        );
        for component in &target.components {
            println!(
                "  {} kind={} state={} ({})",
                terminal_safe_text(&component.identity),
                terminal_safe_text(&component.kind),
                component.state,
                terminal_safe_text(&component.diagnostic)
            );
        }
    }
    for target in &report.hook_targets {
        if !should_print_hook_target(target) {
            continue;
        }
        let action = target
            .action
            .map(|action| format!(" action={action}"))
            .unwrap_or_default();
        println!(
            "native hooks {}: state={}{} path={} ({})",
            target.target,
            target.state,
            action,
            paths.path(&target.path),
            paths.text(&target.diagnostic)
        );
    }
    // An unconfigured, uninstalled scheduler with no run history is the
    // default, not news; doctor still reports it as `autosync_not_installed`.
    if view.all
        || report.autosync.configured
        || report.autosync.installed
        || report.autosync.scheduler_error.is_some()
        || report.autosync.last_run.is_some()
    {
        print_autosync_status_report(&report.autosync);
    }
    println!("sources:");
    if report.sources.is_empty() {
        println!("  none");
    } else {
        for source in &report.sources {
            let error = source
                .error
                .as_ref()
                .map_or(String::new(), |error| format!(" ({error})"));
            let namespace = source
                .namespace
                .as_deref()
                .map_or(String::new(), |namespace| format!(" namespace={namespace}"));
            if view.all {
                let state = if source.enabled {
                    "enabled"
                } else {
                    "disabled"
                };
                println!(
                    "  {:<12} {:<5} priority={:<4} skills={:<3} agents={:<3} plugins={:<3} {}{}{}",
                    terminal_safe_text(&source.id),
                    source.kind,
                    source.priority,
                    source.skill_count,
                    source.agent_count,
                    source.plugin_count,
                    state,
                    error,
                    namespace,
                );
                print_source_provenance(&source.provenance, "    ");
                continue;
            }
            let mut counts = format!("skills={}", source.skill_count);
            if source.agent_count > 0 {
                counts.push_str(&format!(" agents={}", source.agent_count));
            }
            if source.plugin_count > 0 {
                counts.push_str(&format!(" plugins={}", source.plugin_count));
            }
            println!(
                "  {:<12} {:<5} priority={:<4} {}{}{}{}",
                terminal_safe_text(&source.id),
                source.kind,
                source.priority,
                counts,
                if source.enabled { "" } else { " disabled" },
                error,
                namespace,
            );
        }
    }

    if !report.plugins.plugins.is_empty() {
        println!("plugins:");
        for plugin in &report.plugins.plugins {
            println!(
                "  {} state={}",
                terminal_safe_text(&plugin.source_ref),
                plugin.state
            );
            for reason in &plugin.blocking_reasons {
                println!("    blocked: {}", terminal_safe_text(reason));
            }
        }
    }
    if !report.plugins.diagnostics.is_empty() {
        println!("plugin diagnostics:");
        for diagnostic in &report.plugins.diagnostics {
            println!(
                "  {} {}: {}",
                diagnostic.code,
                terminal_safe_text(&diagnostic.subject),
                terminal_safe_text(&diagnostic.message)
            );
        }
    }

    println!("targets:");
    if report.targets.is_empty() {
        println!(
            "  none linked (run: {})",
            store::dalo_command(
                &report.store,
                &format!("target link <{}> [path]", crate::target::LINK_HINT_TARGETS)
            )
        );
    } else {
        for target in &report.targets {
            let state = if !target.linked {
                "unlinked"
            } else if target.exists {
                "linked"
            } else {
                "missing"
            };
            println!(
                "  {:<12} {:<7} {}",
                target.id,
                state,
                paths.root(&target.path)
            );
        }
    }

    println!("active skills:");
    if report.resolution.active_skills.is_empty() {
        println!("  none");
    } else {
        const HUMAN_LIST_LIMIT: usize = 20;
        for skill in report
            .resolution
            .active_skills
            .iter()
            .take(HUMAN_LIST_LIMIT)
        {
            let marker = if skill.local_override {
                " local_override"
            } else {
                ""
            };
            println!("  {} -> {}{}", skill.slot_name, skill.source_ref, marker);
            for binary in &skill.binaries {
                let state = report
                    .binary_states
                    .iter()
                    .find(|item| item.binary.source_ref == binary.source_ref)
                    .map_or_else(|| "unknown".to_owned(), |item| item.state.to_string());
                println!(
                    "    binary {}: {state}",
                    terminal_safe_text(&binary.source_ref)
                );
            }
        }
        let omitted = report
            .resolution
            .active_skills
            .len()
            .saturating_sub(HUMAN_LIST_LIMIT);
        if omitted > 0 {
            let skill_word = if omitted == 1 { "skill" } else { "skills" };
            println!("  … {omitted} more active {skill_word} (use --json for the full inventory)");
        }
    }

    // `needs you` already carries each approval command.
    if !report.resolution.pending_approval_skills.is_empty() {
        println!("pending approval:");
        for skill in &report.resolution.pending_approval_skills {
            println!(
                "  {} -> {}",
                terminal_safe_text(&skill.slot_name),
                terminal_safe_text(&skill.source_ref)
            );
            if let Some(compatibility) = &skill.compatibility {
                println!("    compatibility: {}", terminal_safe_text(compatibility));
            }
        }
    }

    if !report.resolution.unlinked_skills.is_empty() {
        println!("unlinked skills:");
        for skill in &report.resolution.unlinked_skills {
            println!(
                "  {} -> {} reason=shadowed by={}",
                terminal_safe_text(&skill.skill.slot_name),
                terminal_safe_text(&skill.skill.source_ref),
                terminal_safe_text(&skill.shadowed_by)
            );
        }
    }

    if !report.resolution.blocked_skills.is_empty() {
        println!("blocked skills (required closure not linkable):");
        for blocked in &report.resolution.blocked_skills {
            println!(
                "  {} -> {} requires=`{}` reason={}",
                terminal_safe_text(&blocked.skill.slot_name),
                terminal_safe_text(&blocked.skill.source_ref),
                terminal_safe_text(&blocked.requirement),
                resolver::closure_block_reason_name(blocked.reason)
            );
        }
    }

    if !report.blocking_audits.is_empty() {
        println!("security audit blocks:");
        for source_ref in &report.blocking_audits {
            println!(
                "  {} (run: {}; accept only with an explicit --accept-risk reason)",
                terminal_safe_text(source_ref),
                terminal_safe_text(&store::dalo_command(
                    &report.store,
                    &format!(
                        "audit -- {}",
                        crate::error::shell_quote_argument(source_ref)
                    )
                ))
            );
        }
    }

    if !report.audit_failures.is_empty() {
        println!("security audit failures:");
        for failure in &report.audit_failures {
            println!(
                "  {}: {}",
                terminal_safe_text(&failure.source_ref),
                paths.text(&failure.reason)
            );
        }
    }

    // A real entry in a slot is reported once under `needs you`, with both
    // ways out; this section keeps the other blocked operations.
    let blocked_operations = report
        .materialization
        .iter()
        .filter(|operation| {
            operation.status == MaterializeOperationStatus::Blocked
                && !unmanaged_conflicts.contains(operation.link_path.as_path())
        })
        .collect::<Vec<_>>();
    if !blocked_operations.is_empty() {
        println!("materialization blocks:");
        for operation in blocked_operations {
            let reason = operation.reason.as_deref().unwrap_or("blocked");
            println!(
                "  {}: {}",
                paths.path(&operation.link_path),
                paths.text(reason)
            );
        }
    }

    if report
        .resolution
        .diagnostics
        .iter()
        .any(|diagnostic| should_print_resolution_diagnostic(&report.resolution, diagnostic))
    {
        println!("resolution diagnostics:");
        for diagnostic in
            report.resolution.diagnostics.iter().filter(|diagnostic| {
                should_print_resolution_diagnostic(&report.resolution, diagnostic)
            })
        {
            println!(
                "  {}: {}",
                resolver::diagnostic_code_name(diagnostic.code),
                paths.text(&store::contextualize_dalo_commands(
                    &report.store,
                    &diagnostic.message
                ))
            );
        }
    }

    if drift_awaits_sync(&report.lock.drift) {
        // Additions and removals the next sync records are not drift in the
        // sense of something moving underneath the lock. A skill waiting for
        // approval is listed under `pending approval` instead.
        let lines = waiting_for_sync_lines(&waiting_for_sync_drift(&report.lock.drift));
        if !lines.is_empty() {
            println!("waiting for sync:");
        }
        let width = lines
            .iter()
            .map(|(subject, _)| subject.chars().count())
            .max()
            .unwrap_or(0);
        for (subject, change) in lines {
            let padding = " ".repeat(width.saturating_sub(subject.chars().count()));
            println!("  {subject}{padding}  {change}");
        }
    } else if !report.lock.drift.is_empty() {
        println!("lock drift:");
        for drift in &report.lock.drift {
            println!(
                "  {} {}: {}",
                drift.code,
                terminal_safe_text(&drift.subject),
                paths.text(&drift.message)
            );
        }
    }

    if let Some(error) = &report.source_lock_error {
        println!("source lock error: {}", term::terminal_safe_text(error));
    }

    if !report.unmanaged_skills.is_empty() {
        println!("unmanaged skills:");
        for skill in &report.unmanaged_skills {
            if skill.protected {
                print_unmanaged_skill_with_repair_hint(skill, &report.store, Some(&paths));
            } else {
                // `needs you` carries the commands for every unprotected entry.
                println!(
                    "  {} -> {}",
                    terminal_safe_text(&skill.id),
                    paths.path(&skill.path)
                );
            }
        }
    }

    if !report.inventory_warnings.is_empty() {
        print_inventory_warnings(
            &report.inventory_warnings,
            Some(&report.store),
            Some(&paths),
        );
    }

    if !report.agent_inventory_warnings.is_empty() {
        println!("agent inventory warnings:");
        for warning in &report.agent_inventory_warnings {
            println!(
                "  {} {}: {}",
                warning.code,
                paths.path(&warning.path),
                paths.text(&warning.message)
            );
        }
    }

    if !report.plugin_inventory_warnings.is_empty() {
        println!("plugin inventory warnings:");
        for warning in &report.plugin_inventory_warnings {
            println!(
                "  {} {}: {}",
                warning.code,
                paths.path(&warning.path),
                paths.text(&warning.message)
            );
        }
    }

    if !report.target_warnings.is_empty() {
        println!("target warnings:");
        for warning in &report.target_warnings {
            println!(
                "  {} {}: {}",
                warning.code.as_str(),
                paths.path(&warning.path),
                paths.text(&warning.message)
            );
        }
    }

    if !report.instruction_packs.is_empty() {
        println!("instruction packs:");
        for pack in &report.instruction_packs {
            let state = if pack.enabled { "enabled" } else { "available" };
            println!("  {} ({state})", pack.pack_ref());
        }
    }
    if let Some(migration) = &report.v2_migration {
        let packs = migration.global_instructions_to_promote.len();
        let deliveries = migration.instruction_deliveries.len();
        let pack_label = if packs == 1 { "pack" } else { "packs" };
        let delivery_label = if deliveries == 1 {
            "delivery"
        } else {
            "deliveries"
        };
        let summary = match (packs, deliveries) {
            (0, 0) => format!(
                "config schema v{} can be upgraded to v{}",
                migration.config_version_from, migration.config_version_to
            ),
            (p, d) if p > 0 && d > 0 => format!(
                "{p} global instruction {pack_label} to promote and {d} missing target {delivery_label}"
            ),
            (p, 0) => {
                format!("{p} global instruction {pack_label} can be promoted to declarative config")
            }
            (0, d) => format!("{d} missing global instruction target {delivery_label}"),
            _ => unreachable!(),
        };
        println!(
            "v2 migration: {summary}; run `{}` to review and apply",
            store::dalo_command(&report.store, "migrate-v2")
        );
    }

    if !report.instruction_pack_overlaps.is_empty() {
        println!("instruction pack topic overlaps:");
        for overlap in &report.instruction_pack_overlaps {
            println!(
                "  {} <-> {} share: {}",
                overlap.packs[0],
                overlap.packs[1],
                terminal_safe_text(&overlap.topics.join(", "))
            );
        }
    }

    if !report.instruction_block_drifts.is_empty() {
        println!("instruction block drift:");
        for drift in &report.instruction_block_drifts {
            println!(
                "  {}:{} {} at {} ({})",
                drift.source_id,
                drift.pack_id,
                instruction_block_drift_kind_label(drift.kind),
                paths.path(&drift.target),
                paths.text(&drift.message)
            );
        }
    }

    if let Some(mcp) = &report.mcp {
        print_compact_mcp_summary(mcp);
    } else if !report.mcp_team_offers.is_empty() {
        println!("mcp:");
        for offer in &report.mcp_team_offers {
            println!(
                "  not set up; team source {} has {} MCP server definition{}",
                terminal_safe_text(&offer.source),
                offer.definitions,
                if offer.definitions == 1 { "" } else { "s" }
            );
        }
        // `dalo mcp` takes no `--project`; a store path that cannot be
        // printed as itself on one line gets no command.
        let env = crate::mcp::store::Environment::from_process();
        if let Some(command) = crate::mcp::next::core_command(&report.store, &env, "init")
            .as_deref()
            .and_then(term::printable_command)
        {
            println!("  next: {command}");
        }
    }
}

fn print_compact_mcp_summary(mcp: &CompactMcpSummary) {
    let source_word = if mcp.configured_sources == 1 {
        "source"
    } else {
        "sources"
    };
    let server_word = if mcp.selected_servers == 1 {
        "selected server"
    } else {
        "selected servers"
    };
    println!("mcp:");
    let mut details = Vec::new();
    if mcp.pending_approvals > 0 {
        details.push(format!(
            "{} pending approval{}",
            mcp.pending_approvals,
            if mcp.pending_approvals == 1 { "" } else { "s" }
        ));
    }
    if mcp.drift_or_sync_needed > 0 {
        details.push(format!("{} pending sync/drift", mcp.drift_or_sync_needed));
    }
    if mcp.warnings_or_errors > 0 {
        details.push(format!(
            "{} warning{}",
            mcp.warnings_or_errors,
            if mcp.warnings_or_errors == 1 { "" } else { "s" }
        ));
    }
    if mcp.inherited_sources_unchecked > 0 {
        details.push(format!(
            "{} team source{} not checked",
            mcp.inherited_sources_unchecked,
            if mcp.inherited_sources_unchecked == 1 {
                ""
            } else {
                "s"
            }
        ));
    }
    if details.is_empty() {
        println!(
            "  {} {source_word} · {} {server_word} (in sync)",
            mcp.configured_sources, mcp.selected_servers
        );
    } else {
        println!(
            "  {} {source_word} · {} {server_word} ({})",
            mcp.configured_sources,
            mcp.selected_servers,
            details.join(", ")
        );
    }
    if let Some(next_command) = mcp
        .next_command
        .as_deref()
        .and_then(term::printable_command)
    {
        println!("  next: {next_command}");
    }
}

fn print_delivery_reports(
    deliveries: &[SkillDeliveryReport],
    paths: &HumanPathContext,
    suppressed_paths: &BTreeSet<&Path>,
) {
    let mut stdout = std::io::stdout().lock();
    let _ = write_delivery_reports(&mut stdout, deliveries, paths, suppressed_paths);
}

fn write_delivery_reports(
    writer: &mut impl std::io::Write,
    deliveries: &[SkillDeliveryReport],
    paths: &HumanPathContext,
    suppressed_paths: &BTreeSet<&Path>,
) -> std::io::Result<()> {
    let visible = deliveries
        .iter()
        .filter(|delivery| {
            (delivery.mode != crate::inventory::SkillDeliveryMode::Direct || delivery.blocked)
                && !suppressed_paths.contains(delivery.link_path.as_path())
        })
        .collect::<Vec<_>>();
    if visible.is_empty() {
        return Ok(());
    }
    writeln!(writer, "skill delivery:")?;
    for delivery in visible {
        let provider = delivery
            .provider
            .as_deref()
            .map_or_else(|| "-".to_owned(), terminal_safe_text);
        let artifact = delivery
            .artifact_path
            .as_ref()
            .map_or_else(|| "-".to_owned(), |path| paths.path(path));
        writeln!(
            writer,
            "  {} targets={} mode={} provider={} artifact={}{}",
            terminal_safe_text(&delivery.source_ref),
            delivery
                .target_ids
                .iter()
                .map(|id| terminal_safe_text(id))
                .collect::<Vec<_>>()
                .join(","),
            delivery.mode.as_str(),
            provider,
            artifact,
            if delivery.blocked { " blocked" } else { "" }
        )?;
        // The reason can name a foreign symlink's destination.
        if let Some(reason) = &delivery.reason {
            writeln!(writer, "    {}", paths.text(reason))?;
        }
        if let Some(output) = &delivery.planned_output {
            writeln!(writer, "    planned output: {}", terminal_safe_path(output))?;
        }
        if let Some(cache_state) = delivery.cache_state {
            writeln!(writer, "    generated cache: {}", cache_state.as_str())?;
        }
        if let Some(derivation_hash) = &delivery.derivation_hash {
            writeln!(writer, "    derivation: sha256:{derivation_hash}")?;
        }
    }
    Ok(())
}

/// Format a Unix timestamp (seconds) as a UTC calendar time such as
/// `2026-07-17 09:34:09 UTC`, avoiding a calendar dependency.
pub(crate) fn format_unix_utc(secs: u64) -> String {
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    // Howard Hinnant's civil-from-days algorithm for the proleptic Gregorian
    // calendar. `secs` is unsigned, so the era is always non-negative.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// Print scheduler installation and latest durable run status.
pub fn print_autosync_status_report(report: &AutosyncStatusReport) {
    if report.configured != report.installed {
        println!(
            "autosync: configuration mismatch (configured={}, installed={})",
            report.configured, report.installed
        );
    }
    if !report.installed {
        println!("autosync: not installed");
    } else {
        println!(
            "autosync: {} via {} ({})",
            if report.enabled {
                "enabled"
            } else {
                "disabled"
            },
            report.backend.map_or("unknown", |backend| backend.as_str()),
            report
                .schedule
                .map_or("unknown", |schedule| schedule.as_str())
        );
        if !report.enabled
            && let Some(reason) = &report.disabled_reason
        {
            println!("  disabled: {reason}");
        }
        for artifact in &report.artifacts {
            println!("  artifact: {artifact}");
        }
    }
    if let Some(error) = &report.scheduler_error {
        println!("  scheduler error: {error}");
    }
    if let Some(run) = &report.last_run {
        println!(
            "  last run: {} at {}",
            run.outcome.as_str(),
            format_unix_utc(run.last_attempted_at_unix)
        );
        // Only flag staleness for an installed job: without an install the real
        // schedule is unknown, so the daily fallback interval could misfire on a
        // leftover run-state from a previously weekly schedule. Matches the
        // `installed` gate in `doctor` and `status --check`.
        if report.installed
            && crate::autosync::running_run_is_stale(run, report.schedule, crate::store::now_unix())
        {
            println!(
                "  warning: this run started but never recorded a terminal outcome; it was likely interrupted"
            );
        }
        if let Some(success) = run.last_successful_at_unix {
            println!("  last success: {}", format_unix_utc(success));
        }
        if let Some(reason) = &run.reason {
            println!("  reason: {}", terminal_safe_text(reason));
        }
    }
}

/// Print install or uninstall result followed by resulting status.
pub fn print_autosync_mutation_report(report: &AutosyncMutationReport) {
    println!("autosync: {}", report.action);
    print_autosync_status_report(&report.status);
}

/// Facts about one sync run that only its human-readable report uses.
///
/// The JSON report is unchanged; this only decides which steady-state lines a
/// person needs to see again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncOutputContext {
    /// The security preflight covered at least one active skill that is new to
    /// the lock, comes from a source whose recorded commit moved, or had no
    /// cached result at its exact content hash.
    pub preflight_covered_changes: bool,
    /// `local_override` and `shadowed` diagnostics whose slot resolution the
    /// previous lock already recorded, as `(code, source_ref)` pairs.
    pub settled_diagnostics: BTreeSet<(String, String)>,
}

impl SyncOutputContext {
    /// Compare a sync's resolution with the lock it started from.
    ///
    /// `current_sources` are the sources of the lock this sync writes; a dry run
    /// that builds no lock passes `None` and only compares skills and audits.
    #[must_use]
    pub fn new(
        previous: &lockfile::UserLock,
        current_sources: Option<&[lockfile::LockedSource]>,
        resolution: &Resolution,
        fresh_audits: &[String],
    ) -> Self {
        let previous_active = previous
            .active_skills
            .iter()
            .map(|skill| (skill.slot_name.as_str(), skill.source_ref.as_str()))
            .collect::<BTreeSet<_>>();
        let previous_active_refs = previous
            .active_skills
            .iter()
            .map(|skill| skill.source_ref.as_str())
            .collect::<BTreeSet<_>>();
        let previous_unlinked = previous
            .unlinked_skills
            .iter()
            .map(|skill| skill.source_ref.as_str())
            .collect::<BTreeSet<_>>();
        let moved_sources = current_sources.map_or_else(BTreeSet::new, |current| {
            current
                .iter()
                .filter(|source| {
                    previous
                        .sources
                        .iter()
                        .find(|recorded| recorded.id == source.id)
                        .is_none_or(|recorded| recorded.commit != source.commit)
                })
                .map(|source| source.id.as_str())
                .collect::<BTreeSet<_>>()
        });
        let preflight_covered_changes = !fresh_audits.is_empty()
            || resolution.active_skills.iter().any(|skill| {
                !previous_active_refs.contains(skill.source_ref.as_str())
                    || moved_sources.contains(skill.source_id.as_str())
            });

        let mut settled_diagnostics = BTreeSet::new();
        for diagnostic in &resolution.diagnostics {
            let Some(source_ref) = diagnostic.source_ref.as_deref() else {
                continue;
            };
            let settled = match diagnostic.code {
                resolver::ResolutionDiagnosticCode::Shadowed => {
                    previous_unlinked.contains(source_ref)
                        && resolution
                            .unlinked_skills
                            .iter()
                            .filter(|unlinked| unlinked.skill.source_ref == source_ref)
                            .all(|unlinked| {
                                previous_active.contains(&(
                                    unlinked.skill.slot_name.as_str(),
                                    unlinked.shadowed_by.as_str(),
                                ))
                            })
                }
                resolver::ResolutionDiagnosticCode::LocalOverride => {
                    previous_active_refs.contains(source_ref)
                        && resolution
                            .unlinked_skills
                            .iter()
                            .filter(|unlinked| unlinked.shadowed_by == source_ref)
                            .all(|unlinked| {
                                previous_unlinked.contains(unlinked.skill.source_ref.as_str())
                            })
                }
                _ => false,
            };
            if settled {
                settled_diagnostics.insert((
                    resolver::diagnostic_code_name(diagnostic.code).to_owned(),
                    source_ref.to_owned(),
                ));
            }
        }
        Self {
            preflight_covered_changes,
            settled_diagnostics,
        }
    }

    fn is_settled(&self, diagnostic: &resolver::ResolutionDiagnostic) -> bool {
        diagnostic.source_ref.as_deref().is_some_and(|source_ref| {
            self.settled_diagnostics.contains(&(
                resolver::diagnostic_code_name(diagnostic.code).to_owned(),
                source_ref.to_owned(),
            ))
        })
    }
}

/// Print a human-readable sync report.
pub fn print_sync_report(report: &SyncReport, context: &SyncOutputContext) {
    let paths = HumanPathContext::for_sync(report);
    println!("dalo store: {}", paths.root(&report.store));
    for target in paths.target_roots() {
        println!("{}: {}", target.label, paths.root(&target.path));
    }
    for update in &report.source_updates {
        println!("{}", source_update_line(update));
    }
    let unmanaged_conflicts = report
        .operations
        .iter()
        .filter(|operation| is_unmanaged_entry_conflict(operation))
        .map(|operation| operation.link_path.as_path())
        .collect::<BTreeSet<_>>();
    print_delivery_reports(&report.deliveries, &paths, &unmanaged_conflicts);
    if report.operations.is_empty() {
        if !report.instruction_operations.is_empty()
            || !report.instruction_removal_operations.is_empty()
        {
            println!("skill links unchanged");
        } else if report.linked_targets == 0 && !report.resolution.active_skills.is_empty() {
            println!(
                "nothing materialized: {} skills resolved but no targets are linked; run `{}`",
                report.resolution.active_skills.len(),
                terminal_safe_text(&store::dalo_command(
                    &report.store,
                    &format!("target link <{}> [path]", crate::target::LINK_HINT_TARGETS)
                ))
            );
        } else if report.resolution.pending_approval_skills.is_empty()
            && report.resolution.blocked_skills.is_empty()
            && !report
                .resolution
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.requires_review())
            && report.degraded_sources.is_empty()
        {
            println!("nothing to sync: 0 skills materialized; store is up to date");
            for catalog in &report.unselected_catalogs {
                println!(
                    "note: catalog `{}` has {} available {}, none selected; run `{}`",
                    terminal_safe_text(&catalog.source_id),
                    catalog.available_skills,
                    if catalog.available_skills == 1 {
                        "skill"
                    } else {
                        "skills"
                    },
                    terminal_safe_text(&catalog_select_command(&report.store, &catalog.source_id))
                );
            }
        } else {
            println!("nothing materialized: resolution is incomplete");
        }
    } else {
        for operation in &report.operations {
            if let Some(source) = git_missing_preserved_link_source(report, operation) {
                // Not a conflict: without Git the checkout behind this link
                // could not be verified, so the recorded link stays as it is.
                println!(
                    "{} {} {}{} (source `{}` not checked without Git)",
                    term::operation_status(&format!("{:<8}", "kept")),
                    term::operation_status(&format!("{:<10}", "unverified")),
                    paths.path(&operation.link_path),
                    operation
                        .desired_path
                        .as_ref()
                        .map_or(String::new(), |path| format!(" -> {}", paths.path(path))),
                    terminal_safe_text(&source.id)
                );
                continue;
            }
            let status = format!("{:<8}", operation.status.as_str());
            let kind = format!("{:<10}", operation.kind.as_str());
            if is_unmanaged_entry_conflict(operation) {
                let occupant = unmanaged_occupant(&operation.link_path);
                println!(
                    "{} {} {}: {}",
                    term::operation_status(&status),
                    term::operation_status(&kind),
                    paths.path(&operation.link_path),
                    occupant.description()
                );
                for line in unmanaged_fix_lines(
                    &report.store,
                    &unmanaged_selector(&operation.link_path).to_string_lossy(),
                    occupant,
                ) {
                    println!("{:20}{}", "", terminal_safe_text(&line));
                }
                continue;
            }
            let desired = operation
                .desired_path
                .as_ref()
                .map_or(String::new(), |path| format!(" -> {}", paths.path(path)));
            let reason = operation
                .reason
                .as_ref()
                .map_or(String::new(), |reason| format!(" ({})", paths.text(reason)));
            println!(
                "{} {} {}{}{}",
                term::operation_status(&status),
                term::operation_status(&kind),
                paths.path(&operation.link_path),
                desired,
                reason
            );
        }
        print_sync_summary(report);
    }
    print_missing_skill_commands(&report.missing_commands);
    let prefix = if report.operations.is_empty() {
        "  "
    } else {
        ""
    };
    for target in &report.hook_targets {
        if !should_print_hook_target(target) {
            continue;
        }
        let action = target
            .action
            .map(|action| format!(" action={action}"))
            .unwrap_or_default();
        println!(
            "{prefix}hooks {}: state={}{} projected={} ({})",
            terminal_safe_text(&target.target),
            target.state,
            action,
            target.projected_hooks,
            paths.text(&target.diagnostic)
        );
        for line in crate::hook_sync::warning_lines(target) {
            println!("{prefix}  {line}");
        }
    }
    for target in &report.plugin_targets {
        println!(
            "{prefix}plugin {} {}: state={} path={} ({})",
            terminal_safe_text(&target.target),
            terminal_safe_text(&target.plugin),
            target.state,
            paths.path(&target.path),
            paths.text(&target.diagnostic)
        );
    }
    for skill in &report.resolution.pending_approval_skills {
        // The command is escaped as a whole, store path included.
        println!(
            "{prefix}pending approval: {} ({}: {})",
            terminal_safe_text(&skill.source_ref),
            if report.pending_blocking_audits.contains(&skill.source_ref) {
                "blocking security findings; review first"
            } else {
                "run"
            },
            terminal_safe_text(&store::dalo_command(
                &report.store,
                &pending_approval_command(&report.pending_blocking_audits, &skill.source_ref)
            ))
        );
        if let Some(compatibility) = &skill.compatibility {
            println!(
                "{prefix}  compatibility: {}",
                terminal_safe_text(compatibility)
            );
        }
    }
    for blocked in &report.resolution.blocked_skills {
        // The requirement is a frontmatter value.
        println!(
            "{prefix}blocked: {} requires {}",
            terminal_safe_text(&blocked.skill.source_ref),
            terminal_safe_text(&blocked.requirement)
        );
    }
    let git_missing_sources = report
        .degraded_sources
        .iter()
        .filter(|source| source.git_missing())
        .map(|source| terminal_safe_text(&source.id))
        .collect::<Vec<_>>();
    if !git_missing_sources.is_empty() {
        println!(
            "{prefix}warning: {}",
            DaloError::GitMissing {
                program: "git".to_owned()
            }
        );
        println!(
            "{prefix}  not checked: {} (recorded links kept)",
            git_missing_sources.join(", ")
        );
    }
    for source in report
        .degraded_sources
        .iter()
        .filter(|source| !source.git_missing())
    {
        // The reason can carry Git's own stderr; escape it with the ID.
        println!(
            "{prefix}degraded source: {} ({})",
            terminal_safe_text(&source.id),
            paths.text(&source.reason)
        );
    }
    for catalog in &report.degraded_team_catalogs {
        println!(
            "{prefix}degraded team catalog: {} ({})",
            terminal_safe_text(&catalog.source_id),
            paths.text(&catalog.reason)
        );
    }
    for warning in &report.team_catalog_warnings {
        println!("{prefix}team catalog warning: {}", paths.text(warning));
    }
    if !report.inventory_warnings.is_empty() {
        print_inventory_warnings(
            &report.inventory_warnings,
            Some(&report.store),
            Some(&paths),
        );
    }
    for operation in &report.instruction_operations {
        println!(
            "{prefix}instruction {}: {}:{} -> {} ({})",
            operation.action,
            terminal_safe_text(&operation.source_id),
            terminal_safe_text(&operation.pack_id),
            paths.path(&operation.target),
            terminal_safe_text(&operation.commit)
        );
    }
    for operation in &report.instruction_removal_operations {
        println!(
            "{prefix}instruction {}: {}:{} -> {}",
            operation.action,
            terminal_safe_text(&operation.source_id),
            terminal_safe_text(&operation.pack_id),
            paths.path(&operation.target)
        );
        if let Some(warning) = &operation.warning {
            println!("{prefix}  warning: {}", paths.text(warning));
        }
    }
    for catalog in &report.manifest_catalogs {
        println!(
            "{prefix}catalog: {} policy={} requested={} {} -> {} (upstream {})",
            terminal_safe_text(&catalog.source_id),
            catalog.update_policy.as_str(),
            terminal_safe_text(&catalog.requested_ref),
            terminal_safe_text(catalog.old_commit.as_deref().unwrap_or("none")),
            terminal_safe_text(&catalog.commit),
            if catalog.upstream_checked {
                "checked"
            } else {
                "not checked"
            }
        );
    }
    if !report.unrefreshed_tracking_sources.is_empty() {
        println!(
            "{prefix}note: --dry-run did not refresh tracking {}; upstream changes are not reflected; run `{}` to fetch {}",
            pluralized_source_list(&report.unrefreshed_tracking_sources),
            terminal_safe_text(&store::dalo_command(&report.store, "sync")),
            if report.unrefreshed_tracking_sources.len() == 1 {
                "it"
            } else {
                "them"
            }
        );
    }
    // A local override or shadowing the previous sync already recorded is a
    // steady state the user chose; it stays visible in `status`.
    for diagnostic in report.resolution.diagnostics.iter().filter(|diagnostic| {
        should_print_resolution_diagnostic(&report.resolution, diagnostic)
            && !context.is_settled(diagnostic)
    }) {
        // The message can quote a frontmatter value, such as a `requires`
        // entry, and its commands carry the store path.
        println!(
            "{prefix}diagnostic: {}: {}",
            resolver::diagnostic_code_name(diagnostic.code),
            paths.text(&store::contextualize_dalo_commands(
                &report.store,
                &diagnostic.message
            ))
        );
    }
    // The trailer qualifies a preflight this run performed on new or changed
    // content; an unchanged sync has nothing new to qualify.
    if context.preflight_covered_changes && !report.resolution.active_skills.is_empty() {
        println!("{prefix}security preflight: deterministic checks only");
    }
}

/// The Git-missing degraded source whose recorded link `operation` keeps, if
/// any. Sync plans such a link as a blocked conflict to preserve it; without
/// Git it is neither, so the human report names it as kept and unverified.
/// Only the materializer's own degraded preservation counts: a real conflict
/// under the same source, such as a foreign symlink in a desired slot, stays
/// a conflict.
pub(crate) fn git_missing_preserved_link_source<'a>(
    report: &'a SyncReport,
    operation: &MaterializeOperation,
) -> Option<&'a crate::materialize::DegradedSource> {
    crate::materialize::degraded_preserved_link_source(operation, &report.degraded_sources)
        .filter(|source| source.git_missing())
}

/// One line naming the commits a sync advanced a source between and the
/// skills that moved, such as
/// `updated company 3709423 -> 0522f7c: 1 skill changed (incident-review), 1 new (oncall)`.
fn source_update_line(update: &crate::lockfile::SourceUpdate) -> String {
    fn names(names: &[String]) -> String {
        const SHOWN: usize = 5;
        let mut shown = names
            .iter()
            .take(SHOWN)
            .map(|name| terminal_safe_text(name))
            .collect::<Vec<_>>();
        if names.len() > SHOWN {
            shown.push(format!("+{} more", names.len() - SHOWN));
        }
        shown.join(", ")
    }
    let mut parts = Vec::new();
    match &update.changed_skills {
        Some(changed) if !changed.is_empty() => parts.push(format!(
            "{} {} changed ({})",
            changed.len(),
            if changed.len() == 1 {
                "skill"
            } else {
                "skills"
            },
            names(changed)
        )),
        Some(_) => {}
        None => parts.push("changed skills unknown".to_owned()),
    }
    if !update.added.is_empty() {
        parts.push(format!(
            "{} new ({})",
            update.added.len(),
            names(&update.added)
        ));
    }
    if !update.removed.is_empty() {
        parts.push(format!(
            "{} removed ({})",
            update.removed.len(),
            names(&update.removed)
        ));
    }
    if parts.is_empty() {
        parts.push("no skill changes".to_owned());
    }
    format!(
        "updated {} {} -> {}: {}",
        terminal_safe_text(&update.source),
        terminal_safe_text(short_commit(&update.previous_commit)),
        terminal_safe_text(short_commit(&update.commit)),
        parts.join(", ")
    )
}

fn print_sync_summary(report: &SyncReport) {
    let mut created = 0;
    let mut relinked = 0;
    let mut removed = 0;
    let mut unchanged = 0;
    let mut planned = 0;
    let mut blocked = 0;
    let mut unverified = 0;
    for operation in &report.operations {
        if git_missing_preserved_link_source(report, operation).is_some() {
            unverified += 1;
            continue;
        }
        match operation.status {
            crate::materialize::MaterializeOperationStatus::Applied => match operation.kind {
                crate::materialize::MaterializeOperationKind::Create => created += 1,
                crate::materialize::MaterializeOperationKind::Relink => relinked += 1,
                crate::materialize::MaterializeOperationKind::Remove => removed += 1,
                _ => {}
            },
            crate::materialize::MaterializeOperationStatus::Existing => unchanged += 1,
            crate::materialize::MaterializeOperationStatus::Planned => planned += 1,
            crate::materialize::MaterializeOperationStatus::Blocked => blocked += 1,
        }
    }
    let mut outcomes = Vec::new();
    if created > 0 {
        outcomes.push(format!("{created} created"));
    }
    if relinked > 0 {
        outcomes.push(format!("{relinked} relinked"));
    }
    if removed > 0 {
        outcomes.push(format!("{removed} removed"));
    }
    if unchanged > 0 {
        outcomes.push(format!("{unchanged} unchanged"));
    }
    if planned > 0 {
        outcomes.push(format!("{planned} planned"));
    }
    if blocked > 0 {
        outcomes.push(format!("{blocked} blocked"));
    }
    if unverified > 0 {
        outcomes.push(format!("{unverified} kept unverified"));
    }
    let outcomes = if outcomes.is_empty() {
        "no link changes".to_owned()
    } else {
        format!("links: {}", outcomes.join(", "))
    };
    let verb = if report.dry_run {
        "would sync"
    } else {
        "synced"
    };
    println!(
        "{verb}: {} {} across {} {} ({})",
        report.resolution.active_skills.len(),
        if report.resolution.active_skills.len() == 1 {
            "skill"
        } else {
            "skills"
        },
        report.linked_targets,
        if report.linked_targets == 1 {
            "target"
        } else {
            "targets"
        },
        outcomes
    );
}

/// Print one note listing declared skill commands that are not on `PATH`.
///
/// Sync and install print this once, after the summary. Each entry names the
/// skill and command, followed by its `compatibility` text as the install hint.
fn print_missing_skill_commands(missing: &[MissingSkillCommand]) {
    if missing.is_empty() {
        return;
    }
    println!(
        "note: {} declared command(s) missing from PATH:",
        missing.len()
    );
    for entry in missing {
        let hint = entry
            .compatibility
            .as_deref()
            .map_or_else(|| "no install hint declared".to_owned(), terminal_safe_text);
        println!(
            "  {} wants {}: {hint}",
            terminal_safe_text(&entry.source_ref),
            terminal_safe_text(&entry.command),
        );
    }
}

fn pluralized_source_list(ids: &[String]) -> String {
    let source_word = if ids.len() == 1 { "source" } else { "sources" };
    format!(
        "{source_word} {}",
        ids.iter()
            .map(|id| format!("`{}`", terminal_safe_text(id)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Print a human-readable source add report.
pub fn print_source_add_report(report: &SourceAddReport) {
    print_source_add_report_inner(report, None);
}

/// Print a review-first project source declaration preview or result.
pub fn print_project_add_report(report: &crate::project::ProjectAddReport) {
    let verb = if report.applied { "added" } else { "would add" };
    println!(
        "{verb} project source {} from {}",
        terminal_safe_text(&report.source_id),
        terminal_safe_text(&report.url)
    );
    println!(
        "  project: {}",
        terminal_safe_text(&report.project.display().to_string())
    );
    println!(
        "  ref: {} -> {}",
        terminal_safe_text(&report.requested_ref),
        terminal_safe_text(&report.commit)
    );
    println!("  skills:");
    for skill in &report.skills {
        let identity = skill.id.as_deref().unwrap_or(&skill.path);
        println!(
            "    {} ({}){}",
            terminal_safe_text(identity),
            terminal_safe_text(&skill.path),
            skill
                .description
                .as_deref()
                .map(|description| format!(": {}", terminal_safe_text(description)))
                .unwrap_or_default()
        );
    }
    println!("  targets:");
    for target in &report.targets {
        println!(
            "    {} -> {}",
            terminal_safe_text(&target.id),
            terminal_safe_text(&target.directory)
        );
    }
    if !report.applied {
        println!("  declaration change:");
        for line in report.declaration_change.lines() {
            println!("    {}", terminal_safe_text(line));
        }
    }
    println!("next: {}", terminal_safe_text(&report.next_command));
    if report.dry_run {
        println!("note: --dry-run; no project files were changed");
    }
}

/// Print the declaration change and local effects of a project removal.
pub fn print_project_remove_report(report: &crate::project::ProjectRemoveReport) {
    let verb = if report.applied {
        "updated"
    } else {
        "would update"
    };
    println!(
        "{verb} project declaration for {}",
        terminal_safe_text(&report.source_id)
    );
    println!(
        "  selection: {:?} -> {:?}",
        report
            .selection_before
            .iter()
            .map(|value| terminal_safe_text(value))
            .collect::<Vec<_>>(),
        report
            .selection_after
            .iter()
            .map(|value| terminal_safe_text(value))
            .collect::<Vec<_>>()
    );
    print_project_removal_effects(&report.effects);
    println!("\n{}", terminal_safe_text(&report.declaration_change));
    println!("{}", terminal_safe_text(&report.next_command));
}

/// Print local effects without claiming that unavailable pins were resolved.
pub fn print_project_removal_effects(effects: &crate::project::ProjectRemovalEffects) {
    for checkout in &effects.retained_checkouts {
        println!(
            "  retain checkout: {}{}",
            terminal_safe_text(&checkout.path.display().to_string()),
            if checkout.dirty { " (local edits)" } else { "" }
        );
    }
    for skill in &effects.deactivated_skills {
        println!("  stop delivery: {}", terminal_safe_text(skill));
    }
    println!(
        "  source-scoped approvals to revoke: {}",
        effects.approvals_to_revoke
    );
    for operation in &effects.link_operations {
        println!(
            "  {} {} [{}]{}",
            operation.kind.as_str(),
            terminal_safe_text(&operation.link_path.display().to_string()),
            operation.status.as_str(),
            operation
                .reason
                .as_ref()
                .map(|reason| format!(" — {}", terminal_safe_text(reason)))
                .unwrap_or_default()
        );
    }
    if !effects.delivery_preview_complete {
        println!(
            "  Delivery preview is incomplete: install is needed to resolve unavailable declared pins."
        );
    }
}

/// Print a review-first project source update preview or result.
pub fn print_project_update_report(report: &crate::project::ProjectUpdateReport) {
    let verb = if report.applied {
        "updated"
    } else {
        "would update"
    };
    println!(
        "{verb} project source {}",
        terminal_safe_text(&report.source_id)
    );
    println!(
        "  project: {}",
        terminal_safe_text(&report.project.display().to_string())
    );
    println!(
        "  pin: {} -> {} ({})",
        terminal_safe_text(&report.previous_commit),
        terminal_safe_text(&report.commit),
        terminal_safe_text(&report.requested_ref)
    );
    println!(
        "  selection: {} -> {}",
        report.selection_before.len(),
        report.selection_after.len()
    );
    println!("  inventory changes:");
    if report.outcomes.is_empty() {
        println!("    none");
    } else {
        for outcome in &report.outcomes {
            println!(
                "    {}: {}",
                terminal_safe_text(outcome.code.as_str()),
                terminal_safe_text(&outcome.message)
            );
        }
    }
    if !report.dependency_changes.is_empty() {
        println!("  dependency changes:");
        for change in &report.dependency_changes {
            println!(
                "    {}: [{}] -> [{}]",
                terminal_safe_text(&change.skill),
                terminal_safe_text(&change.previous.join(", ")),
                terminal_safe_text(&change.current.join(", "))
            );
        }
    }
    println!("  candidate skills:");
    for skill in &report.skills {
        println!(
            "    {} ({}){}",
            terminal_safe_text(skill.id.as_deref().unwrap_or(&skill.path)),
            terminal_safe_text(&skill.path),
            skill
                .description
                .as_deref()
                .map(|description| format!(": {}", terminal_safe_text(description)))
                .unwrap_or_default()
        );
    }
    if !report.audits.is_empty() {
        println!("  audits:");
        for audit in &report.audits {
            println!(
                "    {}: {}",
                terminal_safe_text(&audit.source_ref),
                terminal_safe_text(&format!("{:?}", audit.status))
            );
        }
    }
    if !report.blocking_reasons.is_empty() {
        println!("  blocked:");
        for reason in &report.blocking_reasons {
            println!("    {}", terminal_safe_text(reason));
        }
    }
    if !report.applied {
        println!("  declaration change:");
        for line in report.declaration_change.lines() {
            println!("    {}", terminal_safe_text(line));
        }
    }
    println!("next: {}", terminal_safe_text(&report.next_command));
    if report.dry_run {
        println!("note: --dry-run; no project files were changed");
    }
}

pub(crate) fn print_source_add_report_with_store(report: &SourceAddReport, store_root: &Path) {
    print_source_add_report_inner(report, Some(store_root));
}

fn print_source_add_report_inner(report: &SourceAddReport, store_root: Option<&Path>) {
    let command_root = store_root.map_or_else(
        || store::resolve_store_path(None).unwrap_or_default(),
        Path::to_path_buf,
    );
    let verb = if report.dry_run { "would add" } else { "added" };
    let policy = if report.source.update_policy.as_deref() == Some("pin") {
        "policy: team (pinned revision; first-party skills trusted, executables still require approval)"
    } else {
        "policy: team (tracks default branch; first-party skills trusted, executables still require approval)"
    };
    if !report.dry_run
        && !report.audits.is_empty()
        && report.inventory_warnings.is_empty()
        && report.audits.iter().all(audit_is_quiet)
    {
        println!(
            "{verb} source {} ({} checked, no findings)",
            report.source.id,
            skill_count_phrase(report.audits.len())
        );
        println!("{policy}");
        print_spec_notes(&report.audits.iter().collect::<Vec<_>>(), &command_root);
    } else {
        println!(
            "{verb} source {} -> {}",
            report.source.id,
            report.source.path.display()
        );
        println!("{policy}");
        if !report.dry_run {
            match report.audits.len() {
                0 if !report.stack_assets.is_empty() => {
                    println!(
                        "found stack assets: {}",
                        format_stack_assets_summary(&report.stack_assets)
                    );
                }
                0 => println!(
                    "warning: no usable skills found; expected each skill at <dir>/SKILL.md"
                ),
                1 => println!("found 1 skill"),
                count => println!("found {count} skills"),
            }
        }
        if !report.inventory_warnings.is_empty() {
            print_inventory_warnings(&report.inventory_warnings, None, None);
        }
        print_preflight_results(&report.audits, &command_root);
    }
    if !report.dry_run {
        let next_subcommand = if report.audits.is_empty() && !report.stack_assets.is_empty() {
            if report.stack_assets.plugins > 0 {
                "plugin list"
            } else if report.stack_assets.instruction_packs > 0 {
                "instructions list"
            } else if report.stack_assets.agents > 0 {
                "agent list"
            } else {
                "mcp status"
            }
        } else {
            "sync"
        };
        let command = store_root.map_or_else(
            || format!("dalo {next_subcommand}"),
            |store_root| store::dalo_command(store_root, next_subcommand),
        );
        println!("next: {command}");
    }
}

fn format_stack_assets_summary(assets: &crate::source::SourceStackAssets) -> String {
    let mut parts = Vec::new();
    if assets.mcp_servers > 0 {
        parts.push(format!(
            "{} MCP server{}",
            assets.mcp_servers,
            if assets.mcp_servers == 1 { "" } else { "s" }
        ));
    }
    if assets.instruction_packs > 0 {
        parts.push(format!(
            "{} instruction pack{}",
            assets.instruction_packs,
            if assets.instruction_packs == 1 {
                ""
            } else {
                "s"
            }
        ));
    }
    if assets.agents > 0 {
        parts.push(format!(
            "{} agent{}",
            assets.agents,
            if assets.agents == 1 { "" } else { "s" }
        ));
    }
    if assets.plugins > 0 {
        parts.push(format!(
            "{} plugin{}",
            assets.plugins,
            if assets.plugins == 1 { "" } else { "s" }
        ));
    }
    parts.join(", ")
}

/// Print inventory warnings without allowing untrusted paths or metadata to
/// control terminal formatting.
fn print_inventory_warnings(
    warnings: &[InventoryWarning],
    store_root: Option<&Path>,
    paths: Option<&HumanPathContext>,
) {
    println!("inventory warnings:");
    for warning in warnings {
        println!(
            "  {} {}: {}",
            warning.code,
            paths.map_or_else(
                || terminal_safe_path(&warning.path),
                |paths| paths.path(&warning.path)
            ),
            paths.map_or_else(
                || terminal_safe_text(&warning.message),
                |paths| paths.text(&warning.message)
            )
        );
        if warning.code == InventoryWarningCode::InvalidSlotName {
            let command = store_root
                .map(|root| store::dalo_command(root, "sync"))
                .unwrap_or_else(|| "dalo sync".to_owned());
            println!(
                "    fix: rename the skill folder or set its frontmatter `name` to a portable lowercase slot name, then run `{}`",
                terminal_safe_text(&command)
            );
        }
    }
}

fn terminal_safe_path(path: &Path) -> String {
    terminal_safe_text(&path.to_string_lossy())
}

pub(crate) fn terminal_safe_text(value: &str) -> String {
    crate::term::terminal_safe_text(value)
}

/// Print a source removal report.
pub fn print_source_remove_report(report: &SourceRemoveReport, store_root: &Path) {
    let mut stdout = std::io::stdout().lock();
    let _ = write_source_remove_report(&mut stdout, report, store_root);
}

/// Write a source removal report to `writer`.
///
/// Paths are compacted like sync and status output: store paths as `store:/`,
/// linked target paths as `target[<id>]:/`, and the home directory as `~`.
pub fn write_source_remove_report(
    writer: &mut impl std::io::Write,
    report: &SourceRemoveReport,
    store_root: &Path,
) -> std::io::Result<()> {
    let paths = HumanPathContext::for_resolve_list(store_root);
    let verb = if report.dry_run {
        "would remove"
    } else {
        "removed"
    };
    writeln!(writer, "{verb} source {}", report.source_id)?;
    if report.kept_checkout {
        writeln!(
            writer,
            "  checkout: retained {} (move or remove it before re-adding source `{}`)",
            paths.path(&report.checkout_path),
            report.source_id
        )?;
    } else if report.cleanup_warnings.is_empty() {
        let action = if report.dry_run {
            "would remove"
        } else {
            "removed"
        };
        writeln!(
            writer,
            "  checkout: {action} {}",
            paths.path(&report.checkout_path)
        )?;
    } else {
        writeln!(
            writer,
            "  checkout: cleanup incomplete {}",
            paths.path(&report.checkout_path)
        )?;
    }
    if !report.cascaded_sources.is_empty() {
        writeln!(
            writer,
            "  manifest-derived sources: {}",
            report.cascaded_sources.join(", ")
        )?;
    }
    if report.dry_run {
        writeln!(
            writer,
            "  approvals: would remove {}",
            report.removed_approvals
        )?;
        if report.removed_catalog_lock {
            writeln!(writer, "  catalog lock: would remove")?;
        }
    } else {
        writeln!(writer, "  approvals removed: {}", report.removed_approvals)?;
        if report.removed_catalog_lock {
            writeln!(writer, "  catalog lock: removed")?;
        }
    }
    if !report.deactivated_skills.is_empty() {
        writeln!(writer, "  deactivated skills:")?;
        for skill in &report.deactivated_skills {
            writeln!(writer, "    {skill}")?;
        }
    }
    if !report.deactivated_instruction_packs.is_empty() {
        writeln!(writer, "  deactivated instruction packs:")?;
        for operation in &report.deactivated_instruction_packs {
            let verb = if report.dry_run {
                "would remove"
            } else {
                operation.action.as_str()
            };
            writeln!(
                writer,
                "    {verb:<12} {}:{} -> {}",
                operation.source_id,
                operation.pack_id,
                paths.path(&operation.target)
            )?;
            if let Some(warning) = &operation.warning {
                writeln!(writer, "      warning: {warning}")?;
            }
        }
    }
    if !report.reconciled_links.is_empty() {
        writeln!(writer, "  reconciled links:")?;
        for link in &report.reconciled_links {
            writeln!(
                writer,
                "    {:<11} {}",
                link.kind.as_str(),
                paths.path(&link.path)
            )?;
        }
    }
    for warning in &report.cleanup_warnings {
        writeln!(writer, "  warning: {warning}")?;
    }
    writeln!(writer, "  affected artifacts:")?;
    for path in &report.affected_paths {
        writeln!(writer, "    {}", paths.path(path))?;
    }
    Ok(())
}

/// Print a human-readable source list report.
pub fn print_source_list_report(report: &SourceListReport) {
    if report.sources.is_empty() {
        println!("no sources configured");
        return;
    }
    for entry in &report.sources {
        let source = &entry.source;
        let managed = source
            .declared_by
            .as_ref()
            .map_or(String::new(), |team| format!(" managed-by={team}"));
        let namespace = source
            .namespace
            .as_deref()
            .map_or(String::new(), |namespace| format!(" namespace={namespace}"));
        println!(
            "{:<12} {:<7} priority={:<4} enabled={} {}{}{}",
            source.id,
            source.kind,
            source.priority,
            source.enabled,
            source.path.display(),
            managed,
            namespace,
        );
        print_source_provenance(&entry.provenance, "  ");
    }
}

fn print_source_provenance(provenance: &SourceProvenance, indent: &str) {
    let mut parts = vec![format!("management={}", provenance.management.as_str())];
    if let Some(origin) = &provenance.origin_url {
        parts.push(format!("origin={origin}"));
    }
    if let Some(requested) = &provenance.requested_ref {
        parts.push(format!("requested={requested}"));
    }
    if let Some(commit) = &provenance.resolved_commit {
        parts.push(format!("resolved={}", short_commit(commit)));
    }
    if provenance.checkout_commit != provenance.resolved_commit
        && let Some(commit) = &provenance.checkout_commit
    {
        parts.push(format!("checkout={}", short_commit(commit)));
    }
    if parts.len() > 1 || provenance.declared_by.is_some() {
        println!("{indent}provenance {}", parts.join(" "));
    }
}

/// Print a human-readable source priority report.
pub fn print_source_priority_report(report: &SourcePriorityReport, store_root: &Path) {
    let verb = if !report.changed {
        "unchanged"
    } else if report.dry_run {
        "would update"
    } else {
        "updated"
    };
    println!(
        "{verb} source {} priority={}",
        report.source.id, report.source.priority
    );
    if report.changed && !report.dry_run {
        print_sync_next_step(store_root, "to update linked targets");
    }
}

/// Print a human-readable source namespace report.
pub fn print_source_namespace_report(report: &SourceNamespaceReport, store_root: &Path) {
    let verb = if !report.changed {
        "unchanged"
    } else if report.dry_run {
        "would update"
    } else {
        "updated"
    };
    match &report.source.namespace {
        Some(namespace) => println!(
            "source `{}` namespace {verb} to `{namespace}` (run: {})",
            report.source.id,
            store::dalo_command(
                store_root,
                &format!("source namespace {} --clear", report.source.id)
            )
        ),
        None => println!("source `{}` namespace {verb}: cleared", report.source.id),
    }
}

/// `source inspect` for a new catalog; `--` keeps a dash-prefixed ID an operand.
fn catalog_inspect_command(store_root: &Path, source_id: &str) -> String {
    store::dalo_command(
        store_root,
        &format!(
            "source inspect -- {}",
            crate::error::shell_quote_argument(source_id)
        ),
    )
}

/// `source select` for a new catalog, with a `<skill>` placeholder to fill in.
fn catalog_select_command(store_root: &Path, source_id: &str) -> String {
    store::dalo_command(
        store_root,
        &format!(
            "source select -- {} <skill>",
            crate::error::shell_quote_argument(source_id)
        ),
    )
}

/// Print a human-readable catalog add report.
pub fn print_catalog_add_report(
    source: &SourceConfig,
    available_skills: Option<usize>,
    inventory_warnings: &[InventoryWarning],
    dry_run: bool,
    store_root: &Path,
) {
    let verb = if dry_run { "would add" } else { "added" };
    println!(
        "{verb} catalog source {} -> {}",
        source.id,
        source.path.display()
    );
    println!("policy: catalog (pinned commit; requires selection and per-skill approval)");
    if let Some(available_skills) = available_skills {
        println!(
            "{} {} available; next: {}, then {}",
            available_skills,
            if available_skills == 1 {
                "skill"
            } else {
                "skills"
            },
            catalog_inspect_command(store_root, &source.id),
            catalog_select_command(store_root, &source.id)
        );
    } else {
        println!(
            "next: {}, then {}",
            catalog_inspect_command(store_root, &source.id),
            catalog_select_command(store_root, &source.id)
        );
    }
    if !inventory_warnings.is_empty() {
        print_inventory_warnings(inventory_warnings, Some(store_root), None);
        if inventory_warnings
            .iter()
            .any(|warning| warning.code == InventoryWarningCode::DuplicateSlotName)
        {
            println!(
                "select duplicate slots by catalog-relative path; a bare slot name is ambiguous"
            );
        }
    }
}

/// Print a human-readable catalog inspect report.
pub fn print_catalog_inspect_report(report: &CatalogInspectReport, store_root: &Path) {
    println!(
        "catalog {}: {} available skill(s)",
        report.source_id,
        report.candidates.len()
    );
    let show_selection = report.candidates.iter().any(|candidate| candidate.selected);
    let show_ids = report
        .candidates
        .iter()
        .any(|candidate| candidate.id.is_some());
    if show_selection {
        println!(
            "  * selected; add a skill with `{}`",
            catalog_select_command(store_root, &report.source_id)
        );
    }
    for candidate in &report.candidates {
        match (show_selection, show_ids) {
            (true, true) => println!(
                "  {} {:<24} id={:<24} {}",
                if candidate.selected { "*" } else { " " },
                candidate.slot_name,
                candidate.id.as_deref().unwrap_or("-"),
                candidate.path
            ),
            (true, false) => println!(
                "  {} {:<24} {}",
                if candidate.selected { "*" } else { " " },
                candidate.slot_name,
                candidate.path
            ),
            (false, true) => println!(
                "    {:<24} id={:<24} {}",
                candidate.slot_name,
                candidate.id.as_deref().unwrap_or("-"),
                candidate.path
            ),
            (false, false) => println!("    {:<24} {}", candidate.slot_name, candidate.path),
        }
        if let Some(compatibility) = &candidate.compatibility {
            println!("      compatibility: {}", terminal_safe_text(compatibility));
        }
    }
}

/// Print a human-readable catalog select report.
pub fn print_catalog_select_report(report: &CatalogSelectReport, store_root: &Path) {
    if !report.added.is_empty()
        && report.removed.is_empty()
        && !report.audits.is_empty()
        && report.audits.iter().all(audit_is_quiet)
        && report.migration_warnings.is_empty()
        && report.binary_cleanup_warnings.is_empty()
        && report.removed_binary_paths.is_empty()
    {
        let checked = if report.audits.len() == 1 {
            "checked".to_owned()
        } else {
            format!("{} checked", skill_count_phrase(report.audits.len()))
        };
        println!(
            "{} {} from {} ({checked}, no findings)",
            if report.dry_run {
                "would select"
            } else {
                "selected"
            },
            report
                .added
                .iter()
                .map(|skill| terminal_safe_text(skill))
                .collect::<Vec<_>>()
                .join(", "),
            terminal_safe_text(&report.source_id)
        );
        if report.audits.len() == 1 {
            if let Some(note) = spec_note_line(store_root, &report.audits[0]) {
                println!("{note}");
            }
        } else {
            print_spec_notes(&report.audits.iter().collect::<Vec<_>>(), store_root);
        }
        if !report.dry_run {
            print_catalog_select_next_step(report, store_root);
        }
        return;
    }
    let mutation = if !report.added.is_empty() {
        Some((
            if report.dry_run {
                "would select"
            } else {
                "selected"
            },
            &report.added,
        ))
    } else if !report.removed.is_empty() {
        Some((
            if report.dry_run {
                "would unselect"
            } else {
                "unselected"
            },
            &report.removed,
        ))
    } else {
        None
    };

    if let Some((verb, changed)) = mutation {
        println!(
            "catalog {}: {verb} {} ({} total selected)",
            terminal_safe_text(&report.source_id),
            terminal_safe_list(changed),
            report.selected.len()
        );
    } else {
        println!(
            "catalog {}: no change",
            terminal_safe_text(&report.source_id)
        );
    }
    print_catalog_selection(&report.selected);
    for path in &report.removed_binary_paths {
        println!("removed: {}", compact_store_path(store_root, path));
    }
    for warning in &report.binary_cleanup_warnings {
        println!("warning: {}", terminal_safe_text(warning));
    }
    print_preflight_results(&report.audits, store_root);
    for warning in &report.migration_warnings {
        println!("warning: {}", terminal_safe_text(warning));
    }
    if mutation.is_some() && !report.dry_run {
        print_catalog_select_next_step(report, store_root);
    }
}

/// Name the audit and approval of every selected skill that still needs one;
/// `dalo sync` would not link it yet. Otherwise sync is the next step.
fn print_catalog_select_next_step(report: &CatalogSelectReport, store_root: &Path) {
    if report.pending_approval.is_empty() {
        print_sync_next_step(store_root, "to update linked targets");
        return;
    }
    for line in catalog_select_approval_steps(report, store_root) {
        println!("{line}");
    }
}

/// One `next:` line per selected skill that still needs approval.
///
/// A skill whose audit blocks gets a review of its findings, and an approval
/// only with an explicit risk acceptance: a plain approval would be refused.
/// That audit is the one `dalo approve skill` runs, so a staged catalog
/// candidate decides over the installed copy this selection checked.
/// A required skill this selection did not audit gets only the audit, whose
/// findings decide how it can be approved. Each complete command is escaped
/// for the terminal, and `--` keeps a reference that starts with `-` from
/// being read as an option.
fn catalog_select_approval_steps(report: &CatalogSelectReport, store_root: &Path) -> Vec<String> {
    report
        .pending_approval
        .iter()
        .map(|source_ref| {
            let quoted = crate::error::shell_quote_argument(source_ref);
            let audit = terminal_safe_text(&store::dalo_command(
                store_root,
                &format!("audit -- {quoted}"),
            ));
            let Some(checked) = report
                .audits
                .iter()
                .find(|audit| &audit.source_ref == source_ref)
            else {
                return format!(
                    "next: {audit} to check required skill {} before approving it",
                    terminal_safe_text(source_ref)
                );
            };
            // `approve skill` audits a staged catalog candidate when one
            // exists, not the installed checkout this selection audited.
            let blocking = report
                .pending_approval_audits
                .get(source_ref)
                .copied()
                .unwrap_or_else(|| checked.is_blocking());
            if blocking {
                let approve = terminal_safe_text(&store::dalo_command(
                    store_root,
                    &format!("approve skill --accept-risk '' -- {quoted}"),
                ));
                format!(
                    "next: review the blocking findings with `{audit}`; only if you accept the risk, run `{approve}` with your reason between the quotes"
                )
            } else {
                let approve = terminal_safe_text(&store::dalo_command(
                    store_root,
                    &format!("approve skill -- {quoted}"),
                ));
                format!("next: {audit}, then {approve}")
            }
        })
        .collect()
}

fn print_catalog_selection(selected: &[String]) {
    if selected.is_empty() {
        println!("  selection: none");
    } else {
        println!("  selection: {}", terminal_safe_list(selected));
    }
}

/// Selection entries are user-controlled catalog paths: escape each one.
fn terminal_safe_list(values: &[String]) -> String {
    values
        .iter()
        .map(|value| terminal_safe_text(value))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Print a human-readable instruction pack mutation report.
pub fn print_instruction_pack_report(report: &InstructionPackReport) {
    let action = if report.dry_run && report.action != "unchanged" {
        format!("would {}", report.action.trim_end_matches('d'))
    } else {
        report.action.clone()
    };
    println!(
        "{} pack {} -> {}",
        action,
        if report.source_id == "local" {
            report.pack_id.clone()
        } else {
            format!("{}:{}", report.source_id, report.pack_id)
        },
        compact_human_path(&report.target)
    );
    if let Some(warning) = &report.warning {
        println!("warning: {}", compact_human_text(warning));
    }
}

/// Print a human-readable catalog drift report.
pub fn print_catalog_drift_report(report: &CatalogDrift, store_root: &Path) {
    for warning in &report.migration_warnings {
        println!("warning: {warning}");
    }
    if report.outcomes.is_empty() {
        println!(
            "catalog {}: up to date (pinned {})",
            report.source_id,
            short_commit(&report.pinned_commit)
        );
        return;
    }
    println!(
        "catalog {}: {} drift outcome(s) (pinned {} -> upstream {})",
        report.source_id,
        report.outcomes.len(),
        short_commit(&report.pinned_commit),
        short_commit(&report.upstream_commit)
    );
    for outcome in &report.outcomes {
        println!("  [{}] {}", outcome.code.as_str(), outcome.message);
        if outcome.code == catalog::DriftCode::SelectedRemoved {
            print_catalog_unselect_hint(store_root, &report.source_id, &outcome.skill);
        }
    }
}

/// Print a reviewed catalog pin-advance plan or result.
pub fn print_catalog_advance_report(report: &CatalogAdvanceReport, store_root: &Path) {
    for warning in &report.migration_warnings {
        println!("warning: {}", terminal_safe_text(warning));
    }
    let action = if report.advanced {
        "advanced"
    } else if report.dry_run {
        "would advance"
    } else if report.old_lock.commit == report.new_lock.commit {
        "unchanged"
    } else {
        "blocked"
    };
    println!(
        "catalog {}: {action} {} -> {}",
        terminal_safe_text(&report.source_id),
        short_commit(&report.old_lock.commit),
        short_commit(&report.new_lock.commit)
    );
    println!(
        "  selection: [{}] -> [{}]",
        terminal_safe_text(&report.selection_before.join(", ")),
        terminal_safe_text(&report.selection_after.join(", "))
    );
    println!(
        "  inventory: {} -> {} entries",
        report.old_lock.inventory.len(),
        report.new_lock.inventory.len()
    );
    for outcome in &report.outcomes {
        println!(
            "  [{}] {}",
            outcome.code.as_str(),
            terminal_safe_text(&outcome.message)
        );
        if outcome.code == catalog::DriftCode::SelectedRemoved {
            print_catalog_unselect_hint(store_root, &report.source_id, &outcome.skill);
        }
    }
    for reason in &report.blocking_reasons {
        println!("  blocked: {}", terminal_safe_text(reason));
        for outcome in report.outcomes.iter().filter(|outcome| {
            outcome.code == catalog::DriftCode::SelectedRemoved
                && reason.contains(&format!("`{}`", outcome.skill))
        }) {
            print_catalog_unselect_hint(store_root, &report.source_id, &outcome.skill);
        }
    }
    if !report.sync.resolution.pending_approval_skills.is_empty() {
        println!(
            "  pending approval: {}",
            terminal_safe_text(
                &report
                    .sync
                    .resolution
                    .pending_approval_skills
                    .iter()
                    .map(|skill| skill.source_ref.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        );
    }
    for blocked in &report.sync.resolution.blocked_skills {
        println!(
            "  inactive: {} requires {} ({})",
            terminal_safe_text(&blocked.skill.source_ref),
            terminal_safe_text(&blocked.requirement),
            crate::resolver::closure_block_reason_name(blocked.reason)
        );
    }
    let changed_operations = report
        .sync
        .operations
        .iter()
        .filter(|operation| operation.kind != crate::materialize::MaterializeOperationKind::NoOp)
        .count();
    println!("  materialization changes: {changed_operations}");
}

fn print_catalog_unselect_hint(store_root: &Path, source_id: &str, skill: &str) {
    let end_of_options = if skill.starts_with('-') { " --" } else { "" };
    let skill = crate::error::shell_quote_argument(skill);
    println!(
        "    run: {}",
        store::dalo_command(
            store_root,
            &format!("source unselect {source_id}{end_of_options} {skill}"),
        )
    );
}

fn short_commit(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// Print an adoption with its preflight: the full audit block when it needs a
/// look, otherwise one clean note on the copy line.
pub fn print_adopt_outcome(audit: &AuditReport, report: &AdoptReport, store_root: &Path) {
    if !audit_is_quiet(audit) {
        print_audit_report(audit);
        print_adopt_report(report, store_root);
        return;
    }
    println!(
        "{} {} -> {} (checked, no findings)",
        report.copy.as_str(),
        report.source_path.display(),
        report.local_path.display()
    );
    if let Some(note) = spec_note_line(store_root, audit) {
        println!("{note}");
    }
    print_adopt_details(report, store_root);
}

/// Print a human-readable adopt report.
pub fn print_adopt_report(report: &AdoptReport, store_root: &Path) {
    println!(
        "{} {} -> {}",
        report.copy.as_str(),
        report.source_path.display(),
        report.local_path.display()
    );
    print_adopt_details(report, store_root);
}

fn print_adopt_details(report: &AdoptReport, store_root: &Path) {
    println!("replacement: {}", report.replacement.as_str());
    if let Some(next_step) = report.next_step.as_deref() {
        println!(
            "note: {}",
            store::contextualize_dalo_commands(store_root, next_step)
        );
    }
}

/// Print a human-readable resolve list report.
pub fn print_resolve_list_report(report: &ResolveListReport, store_root: &Path) {
    let paths = HumanPathContext::for_resolve_list(store_root);
    if report.unmanaged_skills.is_empty()
        && report.owned_skills.is_empty()
        && report.target_warnings.is_empty()
    {
        println!("no blockers, unmanaged skills, or owned symlinks found");
        return;
    }

    if !report.unmanaged_skills.is_empty() {
        println!("unmanaged skills:");
        for skill in &report.unmanaged_skills {
            print_unmanaged_skill_with_repair_hint(skill, store_root, Some(&paths));
        }
    }

    if !report.owned_skills.is_empty() {
        println!("owned symlinks:");
        for skill in &report.owned_skills {
            println!(
                "  {} -> {} ({})",
                skill.id,
                paths.path(&skill.link_path),
                paths.path(&skill.store_path)
            );
        }
    }

    if !report.target_warnings.is_empty() {
        println!("target warnings:");
        for warning in &report.target_warnings {
            println!(
                "  {} {}: {}",
                warning.code.as_str(),
                paths.path(&warning.path),
                paths.text(&warning.message)
            );
        }
    }
}

fn print_unmanaged_skill_with_repair_hint(
    skill: &UnmanagedSkill,
    store_root: &Path,
    paths: Option<&HumanPathContext>,
) {
    let marker = if skill.protected { " protected" } else { "" };
    let path = paths.map_or_else(
        || terminal_safe_path(&skill.path),
        |paths| paths.path(&skill.path),
    );
    println!(
        "  {} -> {}{} ({})",
        skill.id,
        path,
        marker,
        unmanaged_repair_hint(store_root, std::path::Path::new(&skill.id))
    );
}

/// The selector a repair hint names for an unmanaged target entry.
///
/// `status` already reports the bare slot name, and that is the spelling the
/// documentation shows, so `sync` names the same thing rather than the absolute
/// link path it happens to hold. The full path stays the fallback for a link
/// path with no final component, which cannot occur for a target slot.
fn unmanaged_selector(link_path: &Path) -> &Path {
    link_path
        .file_name()
        .map_or(link_path, |slot| Path::new(slot))
}

fn unmanaged_repair_hint(store_root: &Path, selector: &Path) -> String {
    let local_copy_exists = selector.file_name().is_some_and(|slot| {
        StorePaths::new(store_root.to_path_buf())
            .local_skills_dir
            .join(slot)
            .exists()
    });
    let selector = crate::error::shell_quote_path(selector);
    if local_copy_exists {
        return format!(
            "adopt: run `{}` to replace the original; or `{}` to keep it unmanaged",
            store::dalo_command(store_root, &format!("adopt {selector} --replace")),
            store::dalo_command(store_root, &format!("resolve keep {selector}"))
        );
    }
    format!(
        "adopt: run `{}` to copy it into the local source; use `{}` to replace the original",
        store::dalo_command(store_root, &format!("adopt {selector}")),
        store::dalo_command(store_root, &format!("adopt {selector} --replace"))
    )
}

/// What occupies a target slot that Dalo wanted to link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnmanagedOccupant {
    /// A real skill folder (with `SKILL.md`) that `resolve keep` and `adopt`
    /// accept, usually one an agent or person wrote there.
    Skill,
    /// A real folder without `SKILL.md`, which is not an unmanaged skill.
    Folder,
    /// Some other real entry, such as a file.
    Entry,
}

impl UnmanagedOccupant {
    fn description(self) -> &'static str {
        match self {
            Self::Skill | Self::Folder => "a folder you own is already there",
            Self::Entry => "a file you own is already there",
        }
    }
}

fn unmanaged_occupant(path: &Path) -> UnmanagedOccupant {
    if !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        UnmanagedOccupant::Entry
    } else if path.join("SKILL.md").is_file() {
        UnmanagedOccupant::Skill
    } else {
        UnmanagedOccupant::Folder
    }
}

/// The ways out of an occupied slot, as copyable commands.
///
/// A skill folder can be kept or brought in under the selector the unmanaged
/// scan reports. Anything else is not a skill Dalo can keep or adopt, so the
/// only way out is to move it.
fn unmanaged_fix_lines(
    store_root: &Path,
    selector: &str,
    occupant: UnmanagedOccupant,
) -> Vec<String> {
    if occupant != UnmanagedOccupant::Skill {
        return vec![format!(
            "move it aside, then run: {}",
            store::dalo_command(store_root, "sync")
        )];
    }
    let end_of_options = if selector.starts_with('-') { "-- " } else { "" };
    let quoted = crate::error::shell_quote_argument(selector);
    let adopt = if end_of_options.is_empty() {
        format!("adopt {quoted} --replace")
    } else {
        format!("adopt --replace -- {quoted}")
    };
    vec![
        format!(
            "keep yours:   {}",
            store::dalo_command(
                store_root,
                &format!("resolve keep {end_of_options}{quoted}")
            )
        ),
        format!("bring it in:  {}", store::dalo_command(store_root, &adopt)),
    ]
}

fn is_unmanaged_entry_conflict(operation: &MaterializeOperation) -> bool {
    operation.kind == crate::materialize::MaterializeOperationKind::Conflict
        && operation.reason.as_deref().is_some_and(|reason| {
            reason == "real unmanaged entry exists at target slot"
                || reason == "real unmanaged entry appeared at target slot"
        })
}

/// Print a human-readable keep report.
pub fn print_keep_report(report: &KeepReport) {
    let status = if report.existing {
        "existing"
    } else if report.dry_run {
        "planned"
    } else {
        "protected"
    };
    println!("{status} {}", report.skill.path.display());
    if let Some(warning) = report.warning.as_deref() {
        println!("warning: {warning}");
    }
}

/// Print a human-readable unkeep report.
pub fn print_unkeep_report(report: &UnkeepReport) {
    if report.removed.is_empty() {
        println!("no protection found for {}", report.selector);
        return;
    }
    let verb = if report.dry_run {
        "would unprotect"
    } else {
        "unprotected"
    };
    for id in &report.removed {
        println!("{verb} {id}");
    }
}

/// Print a human-readable remove-owned report.
pub fn print_remove_owned_report(report: &RemoveOwnedReport) {
    println!("{} {}", report.status.as_str(), report.link_path.display());
    if let Some(next_step) = report.next_step.as_deref() {
        println!("note: {next_step}");
    }
}

/// Print a human-readable doctor report.
pub fn print_doctor_report(report: &DoctorReport) {
    let mut stdout = std::io::stdout().lock();
    let _ = write_doctor_report(&mut stdout, report);
}

/// Write a human-readable doctor report to `writer`.
pub fn write_doctor_report(
    writer: &mut impl std::io::Write,
    report: &DoctorReport,
) -> std::io::Result<()> {
    let paths = HumanPathContext::for_doctor(report);
    writeln!(writer, "dalo store: {}", paths.root(&report.store))?;
    write_delivery_reports(writer, &report.deliveries, &paths, &BTreeSet::new())?;
    writeln!(
        writer,
        "summary: errors={} warnings={} info={} ok={}",
        report.summary.errors, report.summary.warnings, report.summary.info, report.summary.ok
    )?;
    for finding in report
        .findings
        .iter()
        .filter(|finding| doctor_finding_is_printed(finding))
    {
        for line in doctor_finding_lines(finding, &paths) {
            writeln!(writer, "{line}")?;
        }
    }
    let omitted = report
        .findings
        .iter()
        .filter(|finding| !doctor_finding_is_printed(finding))
        .count();
    if omitted > 0 {
        writeln!(
            writer,
            "details: {omitted} ok {} omitted; use --json for the full report",
            if omitted == 1 { "finding" } else { "findings" }
        )?;
    }
    if report.summary.errors > 0 {
        writeln!(
            writer,
            "hint: rerun `{}` to exit non-zero on errors",
            store::dalo_command(&report.store, "doctor --check")
        )?;
    }
    Ok(())
}

/// Whether a finding is shown in text mode.
///
/// Errors, warnings, and info findings are printed; there are never many info
/// findings, and each one says something about this store. Only the `ok`
/// confirmations are summarized away to keep doctor readable.
fn doctor_finding_is_printed(finding: &DoctorFinding) -> bool {
    finding.severity != DoctorSeverity::Ok
}

/// Render one actionable finding without allowing finding content to control
/// terminal formatting. Source inventory warnings are grouped by their shared
/// code and path so one root cause remains readable when it has several
/// reasons (for example an invalid frontmatter name and folder name).
fn doctor_finding_lines(finding: &DoctorFinding, paths: &HumanPathContext) -> Vec<String> {
    let severity = doctor_severity_label(finding.severity);
    let severity_padding = " ".repeat(7usize.saturating_sub(severity.len()));
    let prefix = format!(
        "{}{} {}",
        term::doctor_severity(severity),
        severity_padding,
        finding.code
    );

    if finding.code == DoctorCode::SourceInventoryDegraded && !finding.inventory_warnings.is_empty()
    {
        let summary = finding
            .message
            .split_once(": ")
            .map_or(finding.message.as_str(), |(summary, _)| summary);
        let mut lines = vec![format!("{prefix}:"), format!("  {}", paths.text(summary))];
        for warning in grouped_source_inventory_warnings(&finding.inventory_warnings) {
            let code = warning.code.to_string();
            let path = paths.path(&warning.path);
            if warning.messages.len() == 1 {
                lines.push(format!(
                    "  {code} at `{path}`: {}",
                    terminal_safe_text(&warning.messages[0])
                ));
            } else {
                lines.push(format!("  {code} at `{path}`:"));
                for message in warning.messages {
                    lines.push(format!("    - {}", terminal_safe_text(&message)));
                }
            }
        }
        if let Some(command) = &finding.next_command {
            lines.push(format!("  next: {}", terminal_safe_text(command)));
        }
        return lines;
    }

    let next = finding
        .next_command
        .as_ref()
        .map_or(String::new(), |command| {
            format!(" next={}", terminal_safe_text(command))
        });
    vec![format!("{prefix}: {}{next}", paths.text(&finding.message))]
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SourceInventoryWarningLine {
    code: InventoryWarningCode,
    path: PathBuf,
    messages: Vec<String>,
}

fn grouped_source_inventory_warnings(
    inventory_warnings: &[InventoryWarning],
) -> Vec<SourceInventoryWarningLine> {
    let mut warnings: Vec<SourceInventoryWarningLine> = Vec::new();
    for inventory_warning in inventory_warnings {
        if let Some(warning) = warnings.iter_mut().find(|warning| {
            warning.code == inventory_warning.code && warning.path == inventory_warning.path
        }) {
            if !warning
                .messages
                .iter()
                .any(|existing| existing == &inventory_warning.message)
            {
                warning.messages.push(inventory_warning.message.clone());
            }
        } else {
            warnings.push(SourceInventoryWarningLine {
                code: inventory_warning.code,
                path: inventory_warning.path.clone(),
                messages: vec![inventory_warning.message.clone()],
            });
        }
    }
    warnings
}

fn doctor_severity_label(severity: DoctorSeverity) -> &'static str {
    match severity {
        DoctorSeverity::Error => "error",
        DoctorSeverity::Warning => "warning",
        DoctorSeverity::Info => "info",
        DoctorSeverity::Ok => "ok",
    }
}

fn instruction_block_drift_kind_label(
    kind: instructions::InstructionBlockDriftKind,
) -> &'static str {
    match kind {
        instructions::InstructionBlockDriftKind::Missing => "missing",
        instructions::InstructionBlockDriftKind::Malformed => "malformed",
        instructions::InstructionBlockDriftKind::Stale => "stale",
        instructions::InstructionBlockDriftKind::SourceMissing => "source_missing",
    }
}

/// Project-scoped agent folders Dalo can point a target at today.
const PROJECT_AGENT_FOLDERS: [&str; 2] = [".claude/skills", ".agents/skills"];

/// Print one informational line when the working directory holds a
/// project-scoped agent folder that no linked target already covers.
///
/// Targets are user-level by default, and a repository-scoped target type is
/// deferred past 1.0, so this only points at the documented recipe.
fn print_project_folder_hint(report: &TargetDetectReport) {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let linked: Vec<PathBuf> = report
        .targets
        .iter()
        .filter(|target| target.linked)
        .filter_map(|target| target.path.as_deref().map(store::comparable_path))
        .collect();
    let uncovered: Vec<&str> = PROJECT_AGENT_FOLDERS
        .into_iter()
        .filter(|relative| {
            let candidate = cwd.join(relative);
            candidate.is_dir() && !linked.contains(&store::comparable_path(&candidate))
        })
        .collect();
    if uncovered.is_empty() {
        return;
    }
    println!(
        "this directory has project-scoped agent folders ({}); Dalo links user-level folders by default — see docs/agents.md \"Project-scoped folders\" for the per-repository recipe",
        uncovered.join(", ")
    );
}

/// Print a human-readable target detection report.
pub fn print_target_detect_report(report: &TargetDetectReport, store_root: &Path) {
    for target in &report.targets {
        let path = target
            .path
            .as_ref()
            .map_or_else(|| "-".to_owned(), |path| path.display().to_string());
        println!(
            "{:<12} {:<12} exists={:<5} linked={:<5} {}",
            target.id,
            target.support.as_str(),
            target.exists,
            target.linked,
            path
        );
    }

    print_project_folder_hint(report);

    let missing_link = report
        .targets
        .iter()
        .find(|target| target.linked && !target.exists);
    let unlinked = report
        .targets
        .iter()
        .find(|target| target.exists && !target.linked);
    if let Some(target) = missing_link {
        let command = if let Some(entry) = crate::target::registry()
            .iter()
            .find(|entry| entry.name == target.name && entry.id != target.id)
        {
            format!("target link {} <path> --name {}", entry.id, target.id)
        } else {
            format!("target link {} <path>", target.id)
        };
        println!(
            "linked target path is missing; recreate it or relink with: {}",
            store::dalo_command(store_root, &command)
        );
    } else if let Some(target) = unlinked {
        println!(
            "next: {}",
            store::dalo_command(store_root, &format!("target link {}", target.id))
        );
    } else if report
        .targets
        .iter()
        .all(|target| !target.exists && !target.linked)
    {
        let installed_parent = report.targets.iter().find(|target| {
            target
                .path
                .as_deref()
                .and_then(Path::parent)
                .is_some_and(Path::is_dir)
        });
        if let Some(target) = installed_parent {
            println!(
                "agent config folder detected for `{}` (no skills directory yet); link it with: {}",
                target.id,
                store::dalo_command(store_root, &format!("target link {}", target.id))
            );
        } else {
            println!(
                "no agent folders found; link any folder with: {}",
                store::dalo_command(store_root, "target link generic <path>")
            );
        }
    } else if report.targets.iter().any(|target| target.exists)
        && report
            .targets
            .iter()
            .filter(|target| target.exists)
            .all(|target| target.linked)
    {
        println!("all detected targets are linked");
    }
}

/// Print a human-readable target link report.
pub fn print_target_link_report(report: &TargetLinkReport) {
    println!(
        "{} target {} -> {}",
        report.status.as_str(),
        report.target_id,
        report.path.display()
    );
    println!("canonical: {}", report.canonical_path.display());
}

/// Print a human-readable target unlink report.
pub fn print_target_unlink_report(report: &TargetUnlinkReport, store_root: &Path) {
    if report.status == crate::target::TargetUnlinkStatus::Missing {
        println!("not linked: {} (no state change)", report.target_id);
        return;
    }
    println!("{} target {}", report.status.as_str(), report.target_id);
    for op in &report.instruction_removals {
        println!(
            "instruction block -> {}: {}",
            compact_human_path(&op.target),
            op.action
        );
        if let Some(warning) = &op.warning {
            println!("  warning: {}", compact_human_text(warning));
        }
    }
    if report.status == crate::target::TargetUnlinkStatus::Unlinked {
        println!(
            "note: owned symlinks remain; run `{}` to remove them",
            store::dalo_command(store_root, "sync")
        );
    }
}

/// Print a team-manifest management mutation.
pub fn print_team_manifest_mutation(report: &TeamManifestMutationReport) {
    let (prefix, action) = if report.dry_run && report.action != TeamManifestAction::Unchanged {
        ("would ", report.action.planned_str())
    } else {
        ("", report.action.as_str())
    };
    let catalog = report
        .catalog_id
        .as_ref()
        .map_or(String::new(), |id| format!(" catalog={id}"));
    println!(
        "{prefix}{} team manifest {}{catalog}",
        action,
        compact_human_path(&report.path)
    );
    for warning in &report.warnings {
        println!("warning: {}", compact_human_text(warning));
    }
}

/// Print a parsed team manifest.
pub fn print_team_manifest_view(report: &TeamManifestView) {
    println!("team manifest: {}", compact_human_path(&report.path));
    if let Some(source) = &report.manifest.source {
        println!(
            "source: {}{}",
            source.id.as_deref().unwrap_or("<missing>"),
            source
                .name
                .as_ref()
                .map_or(String::new(), |name| format!(" ({name})"))
        );
    }
    if report.manifest.catalogs.is_empty() {
        println!("catalogs: none");
        return;
    }
    println!("catalogs:");
    for catalog in &report.manifest.catalogs {
        let skills = if catalog.skills.is_empty() {
            "all".to_owned()
        } else {
            catalog.skills.join(", ")
        };
        println!(
            "  {} version={} skills={} {}",
            catalog.id,
            catalog.version,
            skills,
            compact_human_text(&catalog.url)
        );
    }
}

/// Print a reviewed team catalog pin update.
pub fn print_team_catalog_update(report: &TeamCatalogUpdateReport) {
    print!("{}", team_catalog_update_summary(report));
}

pub(crate) fn team_catalog_update_summary(report: &TeamCatalogUpdateReport) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    writeln!(
        text,
        "team catalog {}: {} -> {} (from {})",
        compact_human_text(&report.catalog_id),
        short_commit(&report.old_commit),
        short_commit(&report.candidate_commit),
        compact_human_text(&report.from_ref)
    )
    .expect("writing to a string cannot fail");
    writeln!(
        text,
        "  pin: {} -> {}",
        report.old_commit, report.candidate_commit
    )
    .expect("writing to a string cannot fail");
    if report.outcomes.is_empty() {
        writeln!(text, "  inventory: unchanged").expect("writing to a string cannot fail");
    } else {
        writeln!(text, "  inventory:").expect("writing to a string cannot fail");
        for outcome in &report.outcomes {
            writeln!(
                text,
                "    {} {}",
                outcome.code.as_str(),
                compact_human_text(&outcome.message)
            )
            .expect("writing to a string cannot fail");
        }
    }
    if report.audits.is_empty() {
        writeln!(text, "  audits: none").expect("writing to a string cannot fail");
    } else {
        writeln!(text, "  audits:").expect("writing to a string cannot fail");
        for audit in &report.audits {
            let status = match audit.status {
                AuditStatus::Clean => "clean",
                AuditStatus::Review => "review",
                AuditStatus::Blocked => "blocked",
            };
            writeln!(
                text,
                "    {} {status} ({} findings, {})",
                compact_human_text(&audit.source_ref),
                audit.static_findings.len(),
                compact_human_text(&audit.content_hash)
            )
            .expect("writing to a string cannot fail");
            if let Some(acceptance) = &audit.risk_acceptance {
                writeln!(
                    text,
                    "      accepted scope: {}",
                    compact_human_text(&acceptance.scope_hash)
                )
                .expect("writing to a string cannot fail");
            }
            for finding in &audit.static_findings {
                writeln!(
                    text,
                    "      {}: {} ({}{})",
                    compact_human_text(&finding.id),
                    compact_human_text(&finding.message),
                    compact_human_text(&finding.path),
                    finding
                        .line
                        .map_or(String::new(), |line| format!(":{line}"))
                )
                .expect("writing to a string cannot fail");
            }
        }
    }
    if let Some(reason) = &report.accepted_risk_reason {
        writeln!(text, "  risk accepted: {}", compact_human_text(reason))
            .expect("writing to a string cannot fail");
    }
    for reason in &report.blocking_reasons {
        writeln!(text, "  blocked: {}", compact_human_text(reason))
            .expect("writing to a string cannot fail");
    }
    for warning in &report.warnings {
        writeln!(text, "  warning: {}", compact_human_text(warning))
            .expect("writing to a string cannot fail");
    }
    let result = if !report.blocking_reasons.is_empty() {
        "not updated"
    } else if report.pull_request_url.is_some() {
        "submitted for review"
    } else if report.updated {
        "updated"
    } else if report.dry_run && report.old_version != report.candidate_commit {
        "would update"
    } else if report.old_version == report.candidate_commit {
        "already current"
    } else {
        "not updated"
    };
    writeln!(text, "  result: {result} (dalo.toml)").expect("writing to a string cannot fail");
    text
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn audit_report_lines_should_escape_all_untrusted_review_text() {
        let report = AuditReport {
            schema_version: 1,
            source_ref: "local:evil\u{1b}[2K".to_owned(),
            skill_path: PathBuf::from("/tmp/evil"),
            content_hash: "sha256\u{7}".to_owned(),
            static_engine_version: "5".to_owned(),
            static_scan_excludes_root_source_metadata: Some(false),
            scanned_at_unix: 0,
            coverage: AuditCoverage::Complete,
            status: AuditStatus::Review,
            max_severity: Some(audit::Severity::Medium),
            static_findings: vec![audit::AuditFinding {
                id: "static.test".to_owned(),
                severity: audit::Severity::Medium,
                category: "category\u{1b}]0;spoof\u{7}".to_owned(),
                path: "evil\u{1b}[31m.sh".to_owned(),
                line: Some(7),
                message: "message\nwith\rcontrols".to_owned(),
                evidence: None,
            }],
            spec_findings: Vec::new(),
            binaries: Vec::new(),
            agent_review: Some(audit::AgentReview {
                provider: audit::AgentProvider::Claude,
                isolation: audit::AgentIsolation::NoTools,
                prompt_version: "2".to_owned(),
                summary: "review\u{1b}[2J summary".to_owned(),
                max_severity: Some(audit::Severity::Medium),
                findings: vec![audit::AuditFinding {
                    id: "agent.test".to_owned(),
                    severity: audit::Severity::Medium,
                    category: "agent category\u{7}".to_owned(),
                    path: "agent\u{1b}]8;;https://example.test\u{7}".to_owned(),
                    line: None,
                    message: "agent message\u{1b}\\control".to_owned(),
                    evidence: None,
                }],
                expected_capabilities: vec!["filesystem\u{1b}[2J-read".to_owned()],
                expected_actions: vec!["read\nreview input".to_owned()],
                undeclared_behaviors: vec!["opens\rterminal title".to_owned()],
            }),
            risk_acceptance: Some(audit::RiskAcceptance {
                reason: "human review\u{1b}]0;spoof\u{7}".to_owned(),
                accepted_at_unix: 0,
                scope_hash: "scope".to_owned(),
            }),
        };

        let lines = audit_report_lines(&report);
        let rendered = lines.join("\n");

        assert!(rendered.contains("capability: filesystem\\u{1b}[2J-read"));
        assert!(rendered.contains("expected action: read\\nreview input"));
        assert!(rendered.contains("undeclared: opens\\rterminal title"));
        assert!(rendered.contains("evil\\u{1b}[31m.sh:7"));
        assert!(rendered.contains("message\\nwith\\rcontrols"));
        assert!(
            lines
                .iter()
                .all(|line| !line.contains(['\n', '\r', '\u{1b}', '\u{7}']))
        );
    }

    #[test]
    fn doctor_finding_lines_should_group_repeated_inventory_warning_paths() {
        let finding = DoctorFinding {
            severity: DoctorSeverity::Error,
            code: DoctorCode::SourceInventoryDegraded,
            message: "source `team` inventory is degraded; sync preserves existing links: invalid_slot_name at `/tmp/team/skills/Review/SKILL.md`: frontmatter name `Review Name` is not a valid slot name; still unsafe; invalid_slot_name at `/tmp/team/skills/Review/SKILL.md`: folder name `Review` is not a valid slot name".to_owned(),
            next_command: Some("rename /tmp/team/skills/Review".to_owned()),
            inventory_warnings: vec![
                InventoryWarning {
                    code: InventoryWarningCode::InvalidSlotName,
                    path: PathBuf::from("/tmp/team/skills/Review/SKILL.md"),
                    message: "frontmatter name `Review Name` is not a valid slot name; still unsafe; invalid_slot_name at `/fake/path`: injected".to_owned(),
                },
                InventoryWarning {
                    code: InventoryWarningCode::InvalidSlotName,
                    path: PathBuf::from("/tmp/team/skills/Review/SKILL.md"),
                    message: "folder name `Review` is not a valid slot name".to_owned(),
                },
            ],
        };

        let paths = HumanPathContext::from_targets_and_home(
            Path::new("/tmp/team"),
            std::iter::empty::<(PathBuf, Vec<String>)>(),
            None,
        );

        assert_eq!(
            doctor_finding_lines(&finding, &paths),
            [
                "error   source_inventory_degraded:",
                "  source `team` inventory is degraded; sync preserves existing links",
                "  invalid_slot_name at `store:/skills/Review/SKILL.md`:",
                "    - frontmatter name `Review Name` is not a valid slot name; still unsafe; invalid_slot_name at `/fake/path`: injected",
                "    - folder name `Review` is not a valid slot name",
                "  next: rename /tmp/team/skills/Review",
            ]
        );
    }

    #[test]
    fn doctor_finding_lines_should_escape_untrusted_controls() {
        let finding = DoctorFinding {
            severity: DoctorSeverity::Warning,
            code: DoctorCode::StoreMissing,
            message: "unsafe\nmessage\u{1b}[2J".to_owned(),
            next_command: Some("dalo doctor\r\nnext".to_owned()),
            inventory_warnings: Vec::new(),
        };

        let paths = HumanPathContext::store_only(Path::new("/tmp/store"));
        let lines = doctor_finding_lines(&finding, &paths);

        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("unsafe\\nmessage\\u{1b}[2J"));
        assert!(lines[0].contains("next=dalo doctor\\r\\nnext"));
        assert!(!lines[0].contains(['\n', '\r', '\u{1b}']));
    }

    #[test]
    fn harness_commands_should_keep_a_quoted_home_path() {
        let context = HumanPathContext::from_targets_and_home(
            Path::new("/srv/store"),
            std::iter::empty::<(PathBuf, Vec<String>)>(),
            Some(PathBuf::from("/home/alice")),
        );

        for command in [
            "`CLAUDE_CONFIG_DIR='/home/alice/c d' claude mcp login --no-browser -- linear`",
            "`CODEX_HOME='/home/alice/c d' codex mcp login --no-browser -- linear`",
        ] {
            assert_eq!(context.text(command), command);
        }
        assert_eq!(context.text("see /home/alice/c d"), "see ~/c d");
    }

    #[test]
    fn human_path_context_should_compact_long_store_target_and_home_paths() {
        let store = PathBuf::from(format!("/tmp/{}/store", "very-long-root-".repeat(12)));
        let target = PathBuf::from(format!("/tmp/{}/target", "very-long-root-".repeat(12)));
        let context = HumanPathContext::from_targets_and_home(
            &store,
            [(target.clone(), vec!["generic".to_owned()])],
            Some(PathBuf::from("/home/alice")),
        );

        assert_eq!(
            context.path(&store.join("local/skills/review")),
            "store:/local/skills/review"
        );
        assert_eq!(
            context.path(&target.join("review")),
            "target[generic]:/review"
        );
        assert_eq!(
            context.root(Path::new("/home/alice/projects/dalo")),
            "~/projects/dalo"
        );
        assert!(context.path(&store.join("local/skills/review")).len() < 40);
        assert_eq!(
            context.text(&format!(
                "missing `{}` but not `{}` or `/foreign{}`",
                store.join("config.toml").display(),
                store.with_file_name("storehouse").display(),
                store.join("config.toml").display()
            )),
            format!(
                "missing `store:/config.toml` but not `{}` or `/foreign{}`",
                store.with_file_name("storehouse").display(),
                store.join("config.toml").display()
            )
        );
    }

    #[test]
    fn human_path_context_should_render_links_under_a_symlinked_home_as_target_paths() {
        let temporary = tempfile::tempdir().expect("tempdir should be created");
        let real_home = temporary.path().join("real-home");
        let home = temporary.path().join("home");
        fs::create_dir_all(real_home.join(".dalo/sources/company/skills/review"))
            .expect("store skill should be created");
        std::os::unix::fs::symlink(&real_home, &home).expect("home link should be created");
        // The target was registered through the symlinked home before its
        // directory existed, so links carry the unresolved spelling while the
        // target root is canonical once the directory exists.
        let store = home.join(".dalo");
        let target = home.join(".claude/skills");
        fs::create_dir_all(&target).expect("target should be created");
        let link = target.join("review");
        std::os::unix::fs::symlink(store.join("sources/company/skills/review"), &link)
            .expect("owned link should be created");
        let context = HumanPathContext::from_targets_and_home(
            &store,
            [(store::comparable_path(&target), vec!["claude".to_owned()])],
            Some(home.clone()),
        );

        assert_eq!(context.path(&link), "target[claude]:/review");
        assert_eq!(
            context.path(&store.join("sources/company/skills/review")),
            "store:/sources/company/skills/review"
        );
        assert_eq!(context.root(&target), "~/.claude/skills");
        assert_eq!(
            HumanPathContext::from_targets_and_home(
                &store,
                std::iter::empty::<(PathBuf, Vec<String>)>(),
                Some(home)
            )
            .root(&link),
            "~/.claude/skills/review"
        );
    }

    #[test]
    fn human_path_context_should_keep_the_bare_store_root_as_a_path() {
        let store = PathBuf::from("/home/alice/project/.dalo");
        let context = HumanPathContext::from_targets_and_home(
            &store,
            std::iter::empty::<(PathBuf, Vec<String>)>(),
            Some(PathBuf::from("/home/alice")),
        );

        assert_eq!(
            context.text(
                "dalo store is not initialized at `/home/alice/project/.dalo`; run `dalo install` first"
            ),
            "dalo store is not initialized at `~/project/.dalo`; run `dalo install` first"
        );
        assert_eq!(
            context.text("missing `/home/alice/project/.dalo/config.toml`"),
            "missing `store:/config.toml`"
        );
    }

    #[test]
    fn human_path_context_should_not_invent_labels_for_unidentified_targets() {
        let store = PathBuf::from("/home/alice/.dalo");
        let context = HumanPathContext::from_targets_and_home(
            &store,
            [
                (
                    PathBuf::from("/home/alice/.agents/skills"),
                    vec!["codex".to_owned()],
                ),
                // A target unlinked before this sync cleaned up its links.
                (PathBuf::from("/home/alice/.claude/skills"), Vec::new()),
            ],
            Some(PathBuf::from("/home/alice")),
        );

        assert_eq!(
            context.path(Path::new("/home/alice/.claude/skills/dalo")),
            "~/.claude/skills/dalo"
        );
        assert_eq!(
            context.path(Path::new("/home/alice/.agents/skills/dalo")),
            "target[codex]:/dalo"
        );
        assert_eq!(
            context
                .target_roots()
                .iter()
                .map(|target| target.label.as_str())
                .collect::<Vec<_>>(),
            ["target[codex]"]
        );
    }

    #[test]
    fn human_path_context_should_keep_colliding_roots_unambiguous() {
        let store = PathBuf::from("/tmp/store");
        let context = HumanPathContext::from_targets_and_home(
            &store,
            [
                (store.clone(), vec!["generic".to_owned()]),
                (
                    PathBuf::from("/tmp/shared-target"),
                    vec!["codex".to_owned(), "claude".to_owned()],
                ),
            ],
            None,
        );

        assert_eq!(
            context.path(&store.join("review")),
            "store+target[generic]:/review"
        );
        assert_eq!(
            context.path(Path::new("/tmp/shared-target/review")),
            "target[claude+codex]:/review"
        );
    }

    #[test]
    fn human_path_context_should_escape_path_controls() {
        let store = PathBuf::from("/tmp/store\n\u{1b}[2J");
        let context = HumanPathContext::from_targets_and_home(
            &store,
            std::iter::empty::<(PathBuf, Vec<String>)>(),
            None,
        );

        assert_eq!(context.root(&store), "/tmp/store\\n\\u{1b}[2J");
        assert_eq!(
            context.path(&store.join("review\rskill")),
            "store:/review\\rskill"
        );
        assert_eq!(
            context.text(&format!(
                "missing `{}`",
                store.join("config.toml").display()
            )),
            "missing `store:/config.toml`"
        );
    }

    #[test]
    fn format_unix_utc_should_render_calendar_time() {
        // 2009-02-13 23:31:30 UTC, a well-known round Unix timestamp.
        assert_eq!(format_unix_utc(1_234_567_890), "2009-02-13 23:31:30 UTC");
        // The Unix epoch itself.
        assert_eq!(format_unix_utc(0), "1970-01-01 00:00:00 UTC");
        // Leap day in a century-leap year (2000 is divisible by 400).
        assert_eq!(format_unix_utc(951_782_400), "2000-02-29 00:00:00 UTC");
        // Century non-leap year (2100 is divisible by 100 but not 400): the day
        // after 2100-02-28 is March 1, not February 29.
        assert_eq!(format_unix_utc(4_107_542_400), "2100-03-01 00:00:00 UTC");
        // Year rollover December 31 -> January 1.
        assert_eq!(format_unix_utc(1_483_228_800), "2017-01-01 00:00:00 UTC");
        // Last second of a year.
        assert_eq!(format_unix_utc(978_307_199), "2000-12-31 23:59:59 UTC");
    }

    #[test]
    fn build_status_report_should_resolve_local_skill() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let skill_dir = store_root.join("local/skills/review");
        fs::create_dir_all(&skill_dir).expect("skill dir should be created");
        fs::write(skill_dir.join("SKILL.md"), "# Review\n").expect("skill should be written");

        let report = build_status_report(&store_root).expect("status should build");

        assert_eq!(
            report.resolution.active_skills[0].source_ref,
            "local:review"
        );
    }

    #[test]
    fn build_next_action_report_should_scan_each_source_once() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let invalid_skill = store_root.join("local/skills/Invalid");
        fs::create_dir_all(&invalid_skill).expect("invalid skill should be created");
        fs::write(invalid_skill.join("SKILL.md"), "# Invalid\n")
            .expect("invalid skill should be written");

        crate::plugin::reset_source_plugin_scan_count();
        let report = build_next_action_report(&store_root).expect("next action should build");

        assert_eq!(
            report.state,
            NextActionState::NeedsAttention,
            "health problems must take precedence over missing-target onboarding"
        );
        assert_eq!(
            crate::plugin::source_plugin_scan_count(),
            1,
            "next must classify already-computed status facts without a doctor or resolver rescan"
        );
    }

    #[test]
    fn inventory_warning_source_ids_should_not_guess_between_prefix_related_sources() {
        let sources = vec![
            ("parent".to_owned(), PathBuf::from("/tmp/sources")),
            ("team".to_owned(), PathBuf::from("/tmp/sources/team")),
        ];
        let warnings = vec![InventoryWarning {
            code: InventoryWarningCode::UnreadablePath,
            path: PathBuf::from("/tmp/sources/team/skills/review/SKILL.md"),
            message: "unreadable".to_owned(),
        }];

        assert!(inventory_warning_source_ids(&sources, &warnings).is_empty());
    }

    #[test]
    fn status_and_doctor_reuse_one_plugin_scan_for_tool_and_hook_reports() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let package = store_root.join("local/plugins/quality");
        fs::create_dir_all(package.join("bin")).expect("tool directory should be created");
        fs::write(
            package.join(crate::plugin::PLUGIN_FILE),
            r#"schema_version = 1
[plugin]
name = "quality"
description = "Quality policy"

[[tool]]
schema_version = 1
id = "detector"
entry = "bin/detect"
runtime = "executable"
platforms = ["macos", "linux"]
argv = []
cwd = "tool_root"
capabilities = ["filesystem_read"]
availability = "required"

[[hook]]
schema_version = 1
id = "protect-shell"
tool = "detector"
subject = "tool_call"
phase = "before"
effect = "allow_deny"
requirement = "required"
timeout_ms = 2000
failure_policy = "fail_closed"
retry = "never"
error_visibility = "model_and_user"
blocking_scope = "matched_event"
bindings = []
matcher = { tool_names = ["Bash"] }

[[hook]]
schema_version = 1
id = "protect-write"
tool = "detector"
subject = "tool_call"
phase = "before"
effect = "allow_deny"
requirement = "required"
timeout_ms = 2000
failure_policy = "fail_closed"
retry = "never"
error_visibility = "model_and_user"
blocking_scope = "matched_event"
bindings = []
matcher = { tool_names = ["Write"] }
"#,
        )
        .expect("plugin manifest should be written");
        let entry = package.join("bin/detect");
        fs::write(&entry, "#!/bin/sh\nexit 0\n").expect("tool entry should be written");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&entry, fs::Permissions::from_mode(0o755))
                .expect("tool entry should be executable");
        }
        let invalid_skill = store_root.join("local/skills/Invalid");
        fs::create_dir_all(&invalid_skill).expect("invalid skill directory should be created");
        fs::write(invalid_skill.join("SKILL.md"), "# Invalid\n")
            .expect("invalid skill should be written");
        let paths = store::StorePaths::new(store_root.clone());
        let mut config = store::read_config(&paths).expect("config should be readable");
        config.plugins.direct.push("local:quality".to_owned());
        store::write_config(&paths, &config).expect("plugin selection should be written");

        crate::plugin::reset_source_plugin_scan_count();
        let report = build_status_report(&store_root).expect("status should build");

        assert_eq!(crate::plugin::source_plugin_scan_count(), 1);
        assert!(
            report
                .plugins
                .plugins
                .iter()
                .any(|plugin| plugin.source_ref == "local:quality"
                    && plugin.state == crate::plugin::PluginState::Selected)
        );
        assert_eq!(report.tools.tools.len(), 1);
        assert_eq!(report.hooks.hooks.len(), 2);
        assert!(
            report
                .inventory_warnings
                .iter()
                .any(|warning| warning.path == invalid_skill.join("SKILL.md"))
        );
        assert!(
            report
                .hooks
                .hooks
                .iter()
                .all(|hook| hook.tool.source_ref == "local:quality#tool:detector")
        );

        crate::plugin::reset_source_plugin_scan_count();
        let doctor = crate::doctor::run_doctor(&store_root);

        assert_eq!(crate::plugin::source_plugin_scan_count(), 1);
        assert!(
            doctor
                .findings
                .iter()
                .any(|finding| finding.code == crate::doctor::DoctorCode::ToolPendingApproval)
        );
        assert!(
            doctor
                .findings
                .iter()
                .any(|finding| { finding.code == crate::doctor::DoctorCode::HookToolUnavailable })
        );
    }

    #[test]
    fn agent_review_disclaimer_should_not_treat_no_findings_as_approval() {
        assert_eq!(
            agent_review_disclaimer(),
            "this review can add findings but cannot approve content; no additional findings are not an endorsement"
        );
    }

    #[test]
    fn agent_review_assessment_should_not_render_an_empty_review_as_safe() {
        assert_eq!(
            agent_review_assessment("This skill is safe.", 0),
            "no additional findings reported by the agent reviewer"
        );
        assert_eq!(
            agent_review_assessment("Found a network request.", 1),
            "Found a network request."
        );
    }

    #[test]
    fn build_status_report_should_report_missing_instruction_block() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let (store_root, target) = setup_enabled_instruction_pack(temp_dir.path(), "Body v1\n");
        fs::write(&target, "user-owned content\n").expect("target should be rewritten");

        let report = build_status_report(&store_root).expect("status should build");

        assert_eq!(report.instruction_block_drifts.len(), 1);
        assert_eq!(
            report.instruction_block_drifts[0].kind,
            instructions::InstructionBlockDriftKind::Missing
        );
    }

    #[test]
    fn build_status_report_should_report_stale_instruction_block() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let (store_root, _target) = setup_enabled_instruction_pack(temp_dir.path(), "Body v1\n");
        fs::write(
            store_root.join("local/instructions/house-style.md"),
            "Body v2\n",
        )
        .expect("pack should be updated");

        let report = build_status_report(&store_root).expect("status should build");

        assert_eq!(report.instruction_block_drifts.len(), 1);
        assert_eq!(
            report.instruction_block_drifts[0].kind,
            instructions::InstructionBlockDriftKind::Stale
        );
    }

    fn setup_enabled_instruction_pack(root: &Path, body: &str) -> (PathBuf, PathBuf) {
        let store_root = root.join("store");
        let target = root.join("AGENTS.md");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root.clone());
        fs::write(paths.local_instructions_dir.join("house-style.md"), body)
            .expect("pack should be written");
        fs::write(&target, "user-owned content\n").expect("target should be seeded");
        instructions::enable_pack(&paths, "house-style", &target, false)
            .expect("pack should be enabled");
        (store_root, target)
    }

    fn resolved_skill(source_ref: &str, slot_name: &str) -> resolver::ResolvedSkill {
        let (source_id, _) = source_ref.split_once(':').expect("ref has a source");
        resolver::ResolvedSkill {
            source_ref: source_ref.to_owned(),
            slot_name: slot_name.to_owned(),
            source_namespace: None,
            id: None,
            source_id: source_id.to_owned(),
            source_kind: SourceKind::Team,
            source_priority: 10,
            path: PathBuf::from(format!("/store/{slot_name}")),
            delivery: crate::inventory::SkillDelivery::Direct,
            compatibility: None,
            binaries: Vec::new(),
            local_override: false,
            requires: Vec::new(),
        }
    }

    fn override_resolution() -> Resolution {
        let mut winner = resolved_skill("local:review", "review");
        winner.local_override = true;
        Resolution {
            active_skills: vec![winner],
            pending_approval_skills: Vec::new(),
            unlinked_skills: vec![resolver::UnlinkedSkill {
                skill: resolved_skill("company:review", "review"),
                status: resolver::UnlinkedStatus::Unlinked,
                reason: resolver::UnlinkedReason::Shadowed,
                shadowed_by: "local:review".to_owned(),
            }],
            blocked_skills: Vec::new(),
            diagnostics: vec![
                resolver::ResolutionDiagnostic {
                    code: resolver::ResolutionDiagnosticCode::LocalOverride,
                    message: "local skill `local:review` overrides another source".to_owned(),
                    source_ref: Some("local:review".to_owned()),
                },
                resolver::ResolutionDiagnostic {
                    code: resolver::ResolutionDiagnosticCode::Shadowed,
                    message: "skill `company:review` is unlinked".to_owned(),
                    source_ref: Some("company:review".to_owned()),
                },
            ],
        }
    }

    #[test]
    fn sync_output_context_should_qualify_only_new_or_changed_preflights() {
        let resolution = override_resolution();
        let first = SyncOutputContext::new(&lockfile::UserLock::empty(), None, &resolution, &[]);
        assert!(first.preflight_covered_changes);
        assert!(first.settled_diagnostics.is_empty());

        let previous = lockfile::build_user_lock(&[], &resolution, None, None);
        let unchanged = SyncOutputContext::new(&previous, None, &resolution, &[]);
        assert!(!unchanged.preflight_covered_changes);
        assert_eq!(unchanged.settled_diagnostics.len(), 2);

        let edited =
            SyncOutputContext::new(&previous, None, &resolution, &["local:review".to_owned()]);
        assert!(edited.preflight_covered_changes);

        let mut moved_lock = previous;
        moved_lock.sources.push(lockfile::LockedSource {
            id: "local".to_owned(),
            kind: SourceKind::Local,
            path: PathBuf::from("/store/local"),
            subpath: None,
            commit: Some("a".repeat(40)),
        });
        let mut current_sources = moved_lock.sources.clone();
        current_sources[0].commit = Some("b".repeat(40));
        let moved = SyncOutputContext::new(&moved_lock, Some(&current_sources), &resolution, &[]);
        assert!(moved.preflight_covered_changes);
        let same = SyncOutputContext::new(&moved_lock, Some(&moved_lock.sources), &resolution, &[]);
        assert!(!same.preflight_covered_changes);
    }

    #[test]
    fn sync_output_context_should_announce_an_override_until_the_lock_records_it() {
        let resolution = override_resolution();
        let mut before_override = resolution.clone();
        before_override.active_skills = vec![resolved_skill("company:review", "review")];
        before_override.unlinked_skills.clear();
        before_override.diagnostics.clear();
        let previous = lockfile::build_user_lock(&[], &before_override, None, None);

        let context = SyncOutputContext::new(&previous, None, &resolution, &[]);

        assert!(context.settled_diagnostics.is_empty());
        assert!(
            resolution
                .diagnostics
                .iter()
                .all(|diagnostic| !context.is_settled(diagnostic))
        );
    }

    #[test]
    fn waiting_for_sync_should_group_subjects_and_name_the_change() {
        let drift = vec![
            LockDrift {
                code: LockDriftCode::SourceAdded,
                subject: "company".to_owned(),
                message: String::new(),
            },
            LockDrift {
                code: LockDriftCode::ActiveRemoved,
                subject: "company:review".to_owned(),
                message: String::new(),
            },
            LockDrift {
                code: LockDriftCode::UnlinkedAdded,
                subject: "company:review".to_owned(),
                message: String::new(),
            },
        ];

        assert!(drift_awaits_sync(&drift));
        assert_eq!(
            waiting_for_sync_phrase(&drift),
            "2 changes waiting for sync"
        );
        assert_eq!(
            waiting_for_sync_lines(&drift),
            vec![
                ("company (source)".to_owned(), "new source".to_owned()),
                (
                    "review (company)".to_owned(),
                    "no longer active, now shadowed".to_owned()
                ),
            ]
        );

        let skills_only = &drift[1..];
        assert_eq!(
            waiting_for_sync_phrase(skills_only),
            "1 skill waiting for sync"
        );
        let mut moved = drift.clone();
        moved.push(LockDrift {
            code: LockDriftCode::SourceCommitChanged,
            subject: "company".to_owned(),
            message: String::new(),
        });
        assert!(!drift_awaits_sync(&moved));
        assert!(!drift_awaits_sync(&[]));

        let selected = vec![
            LockDrift {
                code: LockDriftCode::SourceAdded,
                subject: "public".to_owned(),
                message: String::new(),
            },
            LockDrift {
                code: LockDriftCode::PendingApprovalAdded,
                subject: "public:helper".to_owned(),
                message: String::new(),
            },
        ];
        assert!(drift_awaits_sync(&selected));
        let waiting = waiting_for_sync_drift(&selected);
        assert_eq!(
            waiting_for_sync_lines(&waiting),
            vec![("public (source)".to_owned(), "new source".to_owned())]
        );
        assert_eq!(
            waiting_for_sync_phrase(&waiting),
            "1 change waiting for sync"
        );
        assert!(waiting_for_sync_drift(&selected[1..]).is_empty());
    }

    fn clean_audit(source_ref: &str) -> AuditReport {
        AuditReport {
            schema_version: 1,
            source_ref: source_ref.to_owned(),
            skill_path: PathBuf::from("/tmp/skill"),
            content_hash: "0".repeat(64),
            static_engine_version: "5".to_owned(),
            static_scan_excludes_root_source_metadata: Some(false),
            scanned_at_unix: 0,
            coverage: AuditCoverage::Complete,
            status: AuditStatus::Clean,
            max_severity: None,
            static_findings: Vec::new(),
            spec_findings: Vec::new(),
            binaries: Vec::new(),
            agent_review: None,
            risk_acceptance: None,
        }
    }

    #[test]
    fn audit_summary_should_stay_one_line_only_for_clean_complete_results() {
        let clean = clean_audit("public:review-helper");
        assert!(audit_is_quiet(&clean));

        let mut partial = clean.clone();
        partial.coverage = AuditCoverage::Partial;
        assert!(!audit_is_quiet(&partial));

        let finding = audit::AuditFinding {
            id: "static.test".to_owned(),
            severity: audit::Severity::Low,
            category: "category".to_owned(),
            path: "SKILL.md".to_owned(),
            line: None,
            message: "SKILL.md has no frontmatter\u{1b}[2J".to_owned(),
            evidence: None,
        };
        let mut low = clean.clone();
        low.static_findings.push(finding.clone());
        assert!(!audit_is_quiet(&low));

        let mut review = clean.clone();
        review.status = AuditStatus::Review;
        assert!(!audit_is_quiet(&review));

        let mut noted = clean.clone();
        noted.spec_findings = vec![finding.clone(), finding];
        assert!(audit_is_quiet(&noted));
        let store_root = PathBuf::from("/tmp/dalo-status-test-store");
        assert_eq!(spec_note_line(&store_root, &clean), None);
        let note = spec_note_line(&store_root, &noted).expect("spec notes are summarized");
        assert!(
            note.starts_with("2 spec notes: SKILL.md has no frontmatter"),
            "{note}"
        );
        assert!(note.contains("; 1 more ("), "{note}");
        assert!(
            note.contains("audit -- public:review-helper shows them)"),
            "{note}"
        );
        // A dash-prefixed reference must not parse as an option.
        let mut dashed = noted;
        dashed.source_ref = "-test:plain".to_owned();
        let note = spec_note_line(&store_root, &dashed).expect("spec notes are summarized");
        assert!(note.contains("audit -- -test:plain shows them)"), "{note}");
        assert!(!note.contains('\u{1b}'), "{note}");
    }

    #[test]
    fn catalog_select_approval_steps_should_escape_commands_and_respect_blocking_audits() {
        let store_root = PathBuf::from("/tmp/dalo-select\n\u{1b}[2Jstore");
        let mut blocked = clean_audit("-test:installer");
        blocked.status = AuditStatus::Blocked;
        let mut accepted = clean_audit("-test:accepted");
        accepted.status = AuditStatus::Blocked;
        accepted.risk_acceptance = Some(audit::RiskAcceptance {
            reason: "reviewed".to_owned(),
            accepted_at_unix: 0,
            scope_hash: String::new(),
        });
        let report = CatalogSelectReport {
            source_id: "-test".to_owned(),
            added: vec!["installer".to_owned()],
            removed: Vec::new(),
            selected: Vec::new(),
            dry_run: false,
            audits: vec![
                blocked,
                accepted,
                clean_audit("-test:copy-editing"),
                clean_audit("-test:staged"),
            ],
            migration_warnings: Vec::new(),
            removed_binary_paths: Vec::new(),
            binary_cleanup_warnings: Vec::new(),
            pending_approval: vec![
                "-test:accepted".to_owned(),
                "-test:copy-editing".to_owned(),
                "-test:installer".to_owned(),
                // A required skill this selection did not audit.
                "-test:required\u{202e}".to_owned(),
                // Installed copy clean, staged catalog candidate blocks.
                "-test:staged".to_owned(),
            ],
            added_source_refs: Vec::new(),
            pending_approval_audits: BTreeMap::from([
                ("-test:copy-editing".to_owned(), false),
                ("-test:staged".to_owned(), true),
            ]),
        };

        let steps = catalog_select_approval_steps(&report, &store_root);

        assert_eq!(steps.len(), 5, "{steps:?}");
        for step in &steps {
            assert!(
                !step.contains('\n') && !step.contains('\u{1b}') && !step.contains('\u{202e}'),
                "{step}"
            );
            assert!(step.contains("\\n\\u{1b}[2Jstore"), "{step}");
        }
        assert!(
            steps[0].contains("audit -- -test:accepted, then ")
                && steps[0].ends_with("approve skill -- -test:accepted"),
            "{}",
            steps[0]
        );
        assert!(
            steps[1].ends_with("approve skill -- -test:copy-editing"),
            "{}",
            steps[1]
        );
        assert!(
            steps[2].starts_with("next: review the blocking findings with `dalo --store ")
                && steps[2]
                    .contains(" audit -- -test:installer`; only if you accept the risk, run `")
                && steps[2].ends_with(
                    " approve skill --accept-risk '' -- -test:installer` with your reason between the quotes"
                ),
            "{}",
            steps[2]
        );
        assert!(
            steps[3].starts_with("next: dalo --store ")
                && steps[3].ends_with(
                    " audit -- '-test:required\\u{202e}' to check required skill -test:required\\u{202e} before approving it"
                )
                && !steps[3].contains("approve skill"),
            "{}",
            steps[3]
        );
        // The installed copy passed, but `approve skill` checks the staged
        // candidate, which blocks.
        assert!(
            steps[4].starts_with("next: review the blocking findings with `dalo --store ")
                && steps[4].ends_with(
                    " approve skill --accept-risk '' -- -test:staged` with your reason between the quotes"
                ),
            "{}",
            steps[4]
        );
    }

    #[test]
    fn writer_renderers_format_next_action_and_doctor_reports_without_stdout() {
        let store = PathBuf::from("/tmp/dalo-writer-test");
        let next_report = NextActionReport {
            store: store.clone(),
            initialized: true,
            linked_targets: 1,
            sources: 2,
            active_skills: 3,
            pending_approvals: 0,
            state: NextActionState::SyncNeeded,
            command: Some("dalo sync".to_owned()),
            message: "Sync changes into targets.".to_owned(),
        };
        let mut next_buf = Vec::new();
        write_next_action_report(&mut next_buf, &next_report).unwrap();
        let next_text = String::from_utf8(next_buf).unwrap();
        assert!(next_text.contains("initialized: yes"), "{next_text}");
        assert!(next_text.contains("active skills: 3"), "{next_text}");
        assert!(next_text.contains("dalo sync"), "{next_text}");

        let doctor_report = DoctorReport {
            store,
            summary: crate::doctor::DoctorSummary {
                errors: 1,
                warnings: 0,
                info: 0,
                ok: 1,
            },
            findings: vec![
                crate::doctor::DoctorFinding {
                    code: DoctorCode::StoreExists,
                    severity: DoctorSeverity::Ok,
                    message: "store is initialized".to_owned(),
                    next_command: None,
                    inventory_warnings: Vec::new(),
                },
                crate::doctor::DoctorFinding {
                    code: DoctorCode::SourceMissing,
                    severity: DoctorSeverity::Error,
                    message: "source checkout is missing".to_owned(),
                    next_command: Some("dalo sync".to_owned()),
                    inventory_warnings: Vec::new(),
                },
            ],
            deliveries: Vec::new(),
            installation_plan: None,
        };
        let mut doctor_buf = Vec::new();
        write_doctor_report(&mut doctor_buf, &doctor_report).unwrap();
        let doctor_text = String::from_utf8(doctor_buf).unwrap();
        assert!(
            doctor_text.contains("summary: errors=1 warnings=0 info=0 ok=1"),
            "{doctor_text}"
        );
        assert!(
            doctor_text.contains("details: 1 ok finding omitted"),
            "{doctor_text}"
        );
        assert!(doctor_text.contains("doctor --check"), "{doctor_text}");
    }
}
