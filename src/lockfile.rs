//! Source lock and resolved user lock schemas.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::inventory::SkillDelivery;
use crate::materialize::SyncReport;
use crate::plugin::{
    AppliedPluginPolicy, PluginResolution, PluginState, ResolvedPluginDependency,
    ResolvedPluginMember, SelectionOrigin,
};
use crate::resolver::{Resolution, UnlinkedReason};
use crate::source::{SourceConfig, SourceHeadCache, SourceKind};

/// Current persisted user-lock schema version.
pub const USER_LOCK_SCHEMA_VERSION: u32 = 6;

/// Resolved user lock.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserLock {
    /// Persisted schema version.
    pub schema_version: u32,
    /// Source commit snapshots known to the lock.
    #[serde(default)]
    pub sources: Vec<LockedSource>,
    /// Active skill records.
    #[serde(default)]
    pub active_skills: Vec<LockedSkill>,
    /// Would-be active skills that require local approval.
    #[serde(default)]
    pub pending_approval_skills: Vec<LockedSkill>,
    /// Managed skills present in the store but not linked into targets.
    #[serde(default)]
    pub unlinked_skills: Vec<LockedSkill>,
    /// Target materialization summary from the last successful sync.
    #[serde(default)]
    pub target_materializations: Vec<LockedTargetMaterialization>,
    /// Active instruction packs rendered into instruction-file targets.
    #[serde(default)]
    pub active_instruction_packs: Vec<LockedInstructionPack>,
    /// Canonical target-independent passive plugin resolution.
    #[serde(default)]
    pub plugins: Vec<LockedPlugin>,
    /// Release binaries staged and exposed at the last sync, one per `ready` binary.
    ///
    /// The field is additive and omitted when empty, so a lock without staged
    /// release binaries is byte-compatible with earlier layouts. The schema
    /// version is unchanged; a Dalo build that predates this field rejects a
    /// lock that contains it, because its lock parser denies unknown fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub binaries: Vec<LockedBinary>,
}

/// One staged release binary recorded by sync in the user lock.
///
/// Sync writes a record for every binary whose state is `ready` on the host.
/// The record documents what the last sync observed; `dalo binary list` stays
/// the source of truth for live state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedBinary {
    /// Skill-qualified binary identity, `<source>:<skill>#binary:<id>`.
    pub source_ref: String,
    /// Contract hash the exact approval pins, without the `sha256:` prefix.
    pub contract_hash: String,
    /// Host platform whose asset was verified, such as `linux-x64`.
    pub platform: String,
    /// Pinned lowercase hexadecimal SHA-256 digest of the staged bytes.
    pub digest: String,
    /// Staged file at `binaries/<sha256>/<id>`.
    pub staged_path: PathBuf,
    /// Exposure link at `bin/<id>` that points at the staged file.
    pub exposed_path: PathBuf,
}

/// Canonical passive plugin state retained in the user lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedPlugin {
    /// Canonical `<source-id>:<slot-name>` identity.
    pub source_ref: String,
    /// Plugin slot name.
    pub slot_name: String,
    /// Optional stable identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Complete package-tree hash.
    pub package_hash: String,
    /// Effective closure hash excluding provenance.
    pub closure_hash: String,
    /// Structurally compared selection provenance.
    pub origins: Vec<SelectionOrigin>,
    /// Applied decisions and their provenance, compared structurally.
    pub policies: Vec<AppliedPluginPolicy>,
    /// Canonical state after local policy.
    pub state: PluginState,
    /// Winning plugin when this candidate is shadowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadowed_by: Option<String>,
    /// Resolved passive member states.
    pub members: Vec<ResolvedPluginMember>,
    /// Canonical dependency outcomes.
    #[serde(default)]
    pub dependencies: Vec<ResolvedPluginDependency>,
    /// Deterministic coherence blockers.
    pub blocking_reasons: Vec<String>,
}

/// Source identity captured in the user lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedSource {
    /// Source ID.
    pub id: String,
    /// Source kind.
    pub kind: SourceKind,
    /// Local checkout path.
    pub path: PathBuf,
    /// Optional inventory root inside the checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<PathBuf>,
    /// Optional commit ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// Skill identity captured in the user lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedSkill {
    /// Source-qualified ref.
    pub source_ref: String,
    /// Slot name.
    pub slot_name: String,
    /// Optional stable skill ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Source ID.
    pub source_id: String,
    /// Source kind.
    pub source_kind: SourceKind,
    /// Provider-aware delivery manifest and artifact fingerprints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<SkillDelivery>,
    /// Optional reason when the skill is unlinked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One materialized target slot captured in the user lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedTargetMaterialization {
    /// Target slot path.
    pub link_path: PathBuf,
    /// Desired store path for this slot, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desired_path: Option<PathBuf>,
    /// Materialization operation kind.
    pub kind: String,
    /// Materialization operation status.
    pub status: String,
    /// Optional operation reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One active instruction pack captured in the user lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedInstructionPack {
    /// Pack ID.
    pub pack_id: String,
    /// Instruction-file target the block was rendered into.
    pub target: PathBuf,
    /// Logical target IDs that resolved to this effective destination.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logical_targets: Vec<String>,
    /// Source ID the pack came from.
    pub source_id: String,
    /// Source commit the pack was rendered from, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Pack version, when declared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// SHA-256 of the normalized managed block last rendered by Dalo.
    ///
    /// Used to distinguish edits to a local pack file (where the target block
    /// still matches this recorded rendering and can be refreshed cleanly) from
    /// edits made directly to the target file outside Dalo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_block_hash: Option<String>,
}

/// Drift between the previous lock and the current live resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LockDrift {
    /// Machine-readable drift code.
    pub code: LockDriftCode,
    /// Affected source, skill, or target subject.
    pub subject: String,
    /// Human-readable explanation.
    pub message: String,
}

/// User-lock drift code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LockDriftCode {
    /// A source commit changed since the last lock write.
    SourceCommitChanged,
    /// A source inventory root changed since the last lock write.
    SourceSubpathChanged,
    /// A source disappeared from the live config.
    SourceRemoved,
    /// A source appeared in the live config.
    SourceAdded,
    /// A previously active skill is no longer active.
    ActiveRemoved,
    /// A skill is now active but was not active in the lock.
    ActiveAdded,
    /// A previously unlinked skill is no longer unlinked.
    UnlinkedRemoved,
    /// A skill is now unlinked but was not unlinked in the lock.
    UnlinkedAdded,
    /// A previously pending skill is no longer pending approval.
    PendingApprovalRemoved,
    /// A skill is now pending approval but was not pending in the lock.
    PendingApprovalAdded,
    /// Provider mapping, manifest provenance, or artifact fingerprint changed.
    SkillDeliveryChanged,
    /// A skill's materialized target slot changed without changing its source identity.
    SkillMaterializationChanged,
    /// A selected plugin appeared in the live canonical graph.
    PluginAdded,
    /// A previously selected plugin left the live canonical graph.
    PluginRemoved,
    /// Plugin package, closure, state, origins, or member outcomes changed.
    PluginChanged,
}

impl UserLock {
    /// Empty lock for a new store.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            schema_version: USER_LOCK_SCHEMA_VERSION,
            sources: Vec::new(),
            active_skills: Vec::new(),
            pending_approval_skills: Vec::new(),
            unlinked_skills: Vec::new(),
            target_materializations: Vec::new(),
            active_instruction_packs: Vec::new(),
            plugins: Vec::new(),
            binaries: Vec::new(),
        }
    }
}

/// Build a stable resolved user lock from the current source config and sync result.
#[must_use]
pub fn build_user_lock(
    sources: &[SourceConfig],
    resolution: &Resolution,
    sync_report: Option<&SyncReport>,
    plugins: Option<&PluginResolution>,
) -> UserLock {
    build_user_lock_with_head_cache(
        sources,
        resolution,
        sync_report,
        plugins,
        &mut SourceHeadCache::default(),
    )
}

pub(crate) fn build_user_lock_with_head_cache(
    sources: &[SourceConfig],
    resolution: &Resolution,
    sync_report: Option<&SyncReport>,
    plugins: Option<&PluginResolution>,
    head_cache: &mut SourceHeadCache,
) -> UserLock {
    let mut lock = UserLock {
        schema_version: USER_LOCK_SCHEMA_VERSION,
        sources: locked_sources(sources, resolution, head_cache),
        active_skills: resolution
            .active_skills
            .iter()
            .map(|skill| LockedSkill {
                source_ref: skill.source_ref.clone(),
                slot_name: skill.slot_name.clone(),
                id: skill.id.clone(),
                source_id: skill.source_id.clone(),
                source_kind: skill.source_kind,
                delivery: locked_delivery(skill, sync_report),
                reason: None,
            })
            .collect(),
        pending_approval_skills: resolution
            .pending_approval_skills
            .iter()
            .map(|skill| LockedSkill {
                source_ref: skill.source_ref.clone(),
                slot_name: skill.slot_name.clone(),
                id: skill.id.clone(),
                source_id: skill.source_id.clone(),
                source_kind: skill.source_kind,
                delivery: locked_delivery(skill, None),
                reason: Some("pending_approval".to_owned()),
            })
            .collect(),
        unlinked_skills: resolution
            .unlinked_skills
            .iter()
            .map(|unlinked| LockedSkill {
                source_ref: unlinked.skill.source_ref.clone(),
                slot_name: unlinked.skill.slot_name.clone(),
                id: unlinked.skill.id.clone(),
                source_id: unlinked.skill.source_id.clone(),
                source_kind: unlinked.skill.source_kind,
                delivery: locked_delivery(&unlinked.skill, None),
                reason: Some(unlinked_reason_name(unlinked.reason).to_owned()),
            })
            .collect(),
        target_materializations: sync_report.map_or_else(Vec::new, |report| {
            report
                .operations
                .iter()
                .map(|operation| LockedTargetMaterialization {
                    link_path: operation.link_path.clone(),
                    desired_path: operation.desired_path.clone(),
                    kind: operation.kind.as_str().to_owned(),
                    status: operation.status.as_str().to_owned(),
                    reason: operation.reason.clone(),
                })
                .collect()
        }),
        // Instruction packs are managed by the `instructions` command, not by sync;
        // the caller restores the previous lock's packs after rebuilding.
        active_instruction_packs: Vec::new(),
        // Release binaries come from the binary inventory rather than the resolution;
        // the callers that commit a lock fill them with `binary::lock_records`.
        binaries: Vec::new(),
        plugins: plugins.map_or_else(Vec::new, |resolution| {
            resolution
                .plugins
                .iter()
                .map(|plugin| LockedPlugin {
                    source_ref: plugin.source_ref.clone(),
                    slot_name: plugin.slot_name.clone(),
                    id: plugin.id.clone(),
                    package_hash: plugin.package_hash.clone(),
                    closure_hash: plugin.closure_hash.clone(),
                    origins: plugin.origins.clone(),
                    policies: plugin.policies.clone(),
                    state: plugin.state,
                    shadowed_by: plugin.shadowed_by.clone(),
                    members: plugin.members.clone(),
                    dependencies: plugin.dependencies.clone(),
                    blocking_reasons: plugin.blocking_reasons.clone(),
                })
                .collect()
        }),
    };
    sort_user_lock(&mut lock);
    lock
}

/// Compare a previous user lock with a live lock preview.
#[must_use]
pub fn compare_user_lock(previous: &UserLock, current: &UserLock) -> Vec<LockDrift> {
    let mut drift = Vec::new();

    compare_sources(previous, current, &mut drift);
    compare_skill_refs(
        LockDriftCode::ActiveRemoved,
        LockDriftCode::ActiveAdded,
        "active skill",
        &previous.active_skills,
        &current.active_skills,
        &mut drift,
    );
    compare_skill_delivery(previous, current, &mut drift);
    compare_plugins(previous, current, &mut drift);
    compare_skill_refs(
        LockDriftCode::UnlinkedRemoved,
        LockDriftCode::UnlinkedAdded,
        "unlinked skill",
        &previous.unlinked_skills,
        &current.unlinked_skills,
        &mut drift,
    );
    compare_skill_refs(
        LockDriftCode::PendingApprovalRemoved,
        LockDriftCode::PendingApprovalAdded,
        "pending approval skill",
        &previous.pending_approval_skills,
        &current.pending_approval_skills,
        &mut drift,
    );

    drift.sort_by(|left, right| {
        drift_code_name(left.code)
            .cmp(drift_code_name(right.code))
            .then_with(|| left.subject.cmp(&right.subject))
    });
    drift
}

fn locked_delivery(
    skill: &crate::resolver::ResolvedSkill,
    sync_report: Option<&SyncReport>,
) -> Option<SkillDelivery> {
    match &skill.delivery {
        SkillDelivery::Direct => None,
        delivery @ SkillDelivery::Prebuilt { .. } => Some(delivery.clone()),
        SkillDelivery::Generated { .. } => {
            let mut delivery = skill.delivery.clone();
            if let SkillDelivery::Generated {
                output_fingerprints,
                derivation_hash,
                ..
            } = &mut delivery
                && let Some(report) = sync_report
            {
                for generated in report.deliveries.iter().filter(|generated| {
                    generated.source_ref == skill.source_ref
                        && generated.mode == crate::inventory::SkillDeliveryMode::Generated
                        && !generated.blocked
                }) {
                    if let (Some(provider), Some(fingerprint)) =
                        (&generated.provider, &generated.fingerprint)
                    {
                        output_fingerprints.insert(provider.clone(), fingerprint.clone());
                    }
                    if derivation_hash.is_none() {
                        *derivation_hash = generated.derivation_hash.clone();
                    }
                }
            }
            Some(delivery)
        }
    }
}

fn compare_skill_delivery(previous: &UserLock, current: &UserLock, drift: &mut Vec<LockDrift>) {
    let previous = previous
        .active_skills
        .iter()
        .map(|skill| (skill.source_ref.as_str(), &skill.delivery))
        .collect::<BTreeMap<_, _>>();
    let current = current
        .active_skills
        .iter()
        .map(|skill| (skill.source_ref.as_str(), &skill.delivery))
        .collect::<BTreeMap<_, _>>();
    for source_ref in previous
        .keys()
        .filter(|source_ref| current.contains_key(**source_ref))
    {
        if previous[source_ref] != current[source_ref] {
            drift.push(LockDrift {
                code: LockDriftCode::SkillDeliveryChanged,
                subject: (*source_ref).to_owned(),
                message: format!(
                    "active skill `{source_ref}` delivery mapping or artifact fingerprint changed"
                ),
            });
        }
    }
}

fn locked_sources(
    sources: &[SourceConfig],
    resolution: &Resolution,
    head_cache: &mut SourceHeadCache,
) -> Vec<LockedSource> {
    let mut locked = sources
        .iter()
        .filter(|source| source.enabled)
        .map(|source| LockedSource {
            id: source.id.clone(),
            kind: source.kind,
            path: source.path.clone(),
            subpath: source.subpath.clone(),
            // Catalog pins and inventory fingerprints are tracked in source-lock.toml.
            // Their checkout HEAD is intentionally not a user-lock drift signal.
            commit: (source.kind != SourceKind::Catalog)
                .then(|| {
                    resolved_generated_commit(resolution, &source.id)
                        .or_else(|| head_cache.resolve(source))
                })
                .flatten(),
        })
        .collect::<Vec<_>>();
    locked.sort_by(|left, right| left.id.cmp(&right.id));
    locked
}

fn resolved_generated_commit(resolution: &Resolution, source_id: &str) -> Option<String> {
    resolution
        .active_skills
        .iter()
        .chain(&resolution.pending_approval_skills)
        .chain(
            resolution
                .unlinked_skills
                .iter()
                .map(|unlinked| &unlinked.skill),
        )
        .chain(
            resolution
                .blocked_skills
                .iter()
                .map(|blocked| &blocked.skill),
        )
        .filter(|skill| skill.source_id == source_id)
        .find_map(|skill| match &skill.delivery {
            SkillDelivery::Generated { source_commit, .. } => source_commit.clone(),
            SkillDelivery::Direct | SkillDelivery::Prebuilt { .. } => None,
        })
}

fn sort_user_lock(lock: &mut UserLock) {
    lock.sources.sort_by(|left, right| left.id.cmp(&right.id));
    sort_locked_skills(&mut lock.active_skills);
    sort_locked_skills(&mut lock.pending_approval_skills);
    sort_locked_skills(&mut lock.unlinked_skills);
    lock.target_materializations.sort_by(|left, right| {
        left.link_path
            .cmp(&right.link_path)
            .then_with(|| left.kind.cmp(&right.kind))
    });
    lock.plugins
        .sort_by(|left, right| left.source_ref.cmp(&right.source_ref));
    lock.binaries
        .sort_by(|left, right| left.source_ref.cmp(&right.source_ref));
}

fn compare_plugins(previous: &UserLock, current: &UserLock, drift: &mut Vec<LockDrift>) {
    let previous_plugins = previous
        .plugins
        .iter()
        .map(|plugin| (plugin.source_ref.as_str(), plugin))
        .collect::<BTreeMap<_, _>>();
    let current_plugins = current
        .plugins
        .iter()
        .map(|plugin| (plugin.source_ref.as_str(), plugin))
        .collect::<BTreeMap<_, _>>();
    let identities = previous_plugins
        .keys()
        .chain(current_plugins.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    for identity in identities {
        match (
            previous_plugins.get(identity),
            current_plugins.get(identity),
        ) {
            (Some(previous), Some(current)) if previous != current => drift.push(LockDrift {
                code: LockDriftCode::PluginChanged,
                subject: identity.to_owned(),
                message: format!("plugin `{identity}` canonical state differs from lock"),
            }),
            (Some(_), None) => drift.push(LockDrift {
                code: LockDriftCode::PluginRemoved,
                subject: identity.to_owned(),
                message: format!("plugin `{identity}` is no longer selected"),
            }),
            (None, Some(_)) => drift.push(LockDrift {
                code: LockDriftCode::PluginAdded,
                subject: identity.to_owned(),
                message: format!("plugin `{identity}` is not present in the lock"),
            }),
            _ => {}
        }
    }
}

fn sort_locked_skills(skills: &mut [LockedSkill]) {
    skills.sort_by(|left, right| {
        left.slot_name
            .cmp(&right.slot_name)
            .then_with(|| left.source_ref.cmp(&right.source_ref))
    });
}

fn compare_sources(previous: &UserLock, current: &UserLock, drift: &mut Vec<LockDrift>) {
    let previous_sources = previous
        .sources
        .iter()
        .map(|source| (source.id.as_str(), source))
        .collect::<BTreeMap<_, _>>();
    let current_sources = current
        .sources
        .iter()
        .map(|source| (source.id.as_str(), source))
        .collect::<BTreeMap<_, _>>();
    let source_ids = previous_sources
        .keys()
        .chain(current_sources.keys())
        .copied()
        .collect::<BTreeSet<_>>();

    for source_id in source_ids {
        match (
            previous_sources.get(source_id),
            current_sources.get(source_id),
        ) {
            (Some(previous_source), Some(current_source))
                if previous_source.subpath != current_source.subpath =>
            {
                drift.push(LockDrift {
                    code: LockDriftCode::SourceSubpathChanged,
                    subject: source_id.to_owned(),
                    message: format!("source `{source_id}` subpath differs from lock"),
                });
            }
            (Some(previous_source), Some(current_source))
                if previous_source.kind != current_source.kind
                    || (previous_source.kind != SourceKind::Catalog
                        && current_source.kind != SourceKind::Catalog
                        && previous_source.commit != current_source.commit) =>
            {
                drift.push(LockDrift {
                    code: LockDriftCode::SourceCommitChanged,
                    subject: source_id.to_owned(),
                    message: if previous_source.kind != current_source.kind {
                        format!("source `{source_id}` kind differs from lock")
                    } else {
                        format!("source `{source_id}` commit differs from lock")
                    },
                });
            }
            (Some(_), None) => drift.push(LockDrift {
                code: LockDriftCode::SourceRemoved,
                subject: source_id.to_owned(),
                message: format!("source `{source_id}` is no longer configured"),
            }),
            (None, Some(_)) => drift.push(LockDrift {
                code: LockDriftCode::SourceAdded,
                subject: source_id.to_owned(),
                message: format!("source `{source_id}` is not present in the lock"),
            }),
            _ => {}
        }
    }
}

fn compare_skill_refs(
    removed_code: LockDriftCode,
    added_code: LockDriftCode,
    label: &str,
    previous: &[LockedSkill],
    current: &[LockedSkill],
    drift: &mut Vec<LockDrift>,
) {
    let previous_refs = previous
        .iter()
        .map(|skill| skill.source_ref.as_str())
        .collect::<BTreeSet<_>>();
    let current_refs = current
        .iter()
        .map(|skill| skill.source_ref.as_str())
        .collect::<BTreeSet<_>>();

    for source_ref in previous_refs.difference(&current_refs) {
        drift.push(LockDrift {
            code: removed_code,
            subject: (*source_ref).to_owned(),
            message: format!("{label} `{source_ref}` is no longer in the live resolution"),
        });
    }
    for source_ref in current_refs.difference(&previous_refs) {
        drift.push(LockDrift {
            code: added_code,
            subject: (*source_ref).to_owned(),
            message: format!("{label} `{source_ref}` is not present in the lock"),
        });
    }

    let previous_by_ref = previous
        .iter()
        .map(|skill| (skill.source_ref.as_str(), skill))
        .collect::<BTreeMap<_, _>>();
    let current_by_ref = current
        .iter()
        .map(|skill| (skill.source_ref.as_str(), skill))
        .collect::<BTreeMap<_, _>>();
    for source_ref in previous_by_ref
        .keys()
        .filter(|source_ref| current_by_ref.contains_key(**source_ref))
    {
        let previous_skill = previous_by_ref[source_ref];
        let current_skill = current_by_ref[source_ref];
        if previous_skill.slot_name != current_skill.slot_name {
            drift.push(LockDrift {
                code: LockDriftCode::SkillMaterializationChanged,
                subject: (*source_ref).to_owned(),
                message: format!(
                    "skill `{source_ref}` materializes as `{}` instead of `{}`",
                    current_skill.slot_name, previous_skill.slot_name
                ),
            });
        }
    }
}

fn unlinked_reason_name(reason: UnlinkedReason) -> &'static str {
    match reason {
        UnlinkedReason::Shadowed => "shadowed",
    }
}

fn drift_code_name(code: LockDriftCode) -> &'static str {
    match code {
        LockDriftCode::SourceCommitChanged => "source_commit_changed",
        LockDriftCode::SourceSubpathChanged => "source_subpath_changed",
        LockDriftCode::SourceRemoved => "source_removed",
        LockDriftCode::SourceAdded => "source_added",
        LockDriftCode::ActiveRemoved => "active_removed",
        LockDriftCode::ActiveAdded => "active_added",
        LockDriftCode::UnlinkedRemoved => "unlinked_removed",
        LockDriftCode::UnlinkedAdded => "unlinked_added",
        LockDriftCode::PendingApprovalRemoved => "pending_approval_removed",
        LockDriftCode::PendingApprovalAdded => "pending_approval_added",
        LockDriftCode::SkillDeliveryChanged => "skill_delivery_changed",
        LockDriftCode::SkillMaterializationChanged => "skill_materialization_changed",
        LockDriftCode::PluginAdded => "plugin_added",
        LockDriftCode::PluginRemoved => "plugin_removed",
        LockDriftCode::PluginChanged => "plugin_changed",
    }
}

impl LockDriftCode {
    /// Whether the next `sync` simply records this drift.
    ///
    /// These codes describe a resolution that gained or lost a source, an active
    /// or shadowed skill, a pending approval, or a plugin since the last sync,
    /// which is what adding, selecting, approving, or removing content produces.
    /// The other codes mean something recorded in the lock moved underneath it,
    /// such as a source commit, inventory directory, delivery artifact, target
    /// slot, or plugin state, and deserve a look before syncing.
    #[must_use]
    pub const fn awaits_sync(self) -> bool {
        matches!(
            self,
            Self::SourceAdded
                | Self::SourceRemoved
                | Self::ActiveAdded
                | Self::ActiveRemoved
                | Self::UnlinkedAdded
                | Self::UnlinkedRemoved
                | Self::PendingApprovalAdded
                | Self::PendingApprovalRemoved
                | Self::PluginAdded
                | Self::PluginRemoved
        )
    }
}

impl std::fmt::Display for LockDriftCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(drift_code_name(*self))
    }
}

/// One source whose recorded commit a sync advanced, with the skills that moved.
///
/// Skills are the ones the lock records for the source: active, pending
/// approval and shadowed. Names drop the `<source-id>:` prefix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceUpdate {
    /// Source ID.
    pub source: String,
    /// Commit the previous lock recorded.
    pub previous_commit: String,
    /// Commit this sync recorded.
    pub commit: String,
    /// Skills recorded before and after whose directory changed between the
    /// two commits; `None` when Git could not compare them.
    pub changed_skills: Option<Vec<String>>,
    /// Skills recorded now but not before.
    pub added: Vec<String>,
    /// Skills recorded before but not now.
    pub removed: Vec<String>,
}

/// Compare two locks and report every source whose recorded commit moved.
///
/// A source new to the lock is not an update. `resolution` supplies the skill
/// directories that decide which skills a commit range changed; `changed_paths`
/// lists the paths that differ between two commits of a source checkout,
/// relative to that checkout.
pub fn source_updates(
    previous: &UserLock,
    current: &UserLock,
    resolution: &Resolution,
    mut changed_paths: impl FnMut(&LockedSource, &str, &str) -> Option<Vec<PathBuf>>,
) -> Vec<SourceUpdate> {
    let skill_paths = resolution
        .active_skills
        .iter()
        .chain(&resolution.pending_approval_skills)
        .chain(
            resolution
                .unlinked_skills
                .iter()
                .map(|unlinked| &unlinked.skill),
        )
        .map(|skill| (skill.source_ref.as_str(), skill.path.as_path()))
        .collect::<BTreeMap<_, _>>();
    current
        .sources
        .iter()
        .filter_map(|source| {
            let commit = source.commit.as_deref()?;
            let previous_commit = previous
                .sources
                .iter()
                .find(|recorded| recorded.id == source.id)?
                .commit
                .as_deref()?;
            if previous_commit == commit {
                return None;
            }
            let before = locked_skill_refs(previous, &source.id);
            let after = locked_skill_refs(current, &source.id);
            let name = |source_ref: &str| {
                source_ref
                    .strip_prefix(&format!("{}:", source.id))
                    .unwrap_or(source_ref)
                    .to_owned()
            };
            let changed_skills =
                changed_paths(source, previous_commit, commit).and_then(|changed| {
                    // A symlink on the way to the scoped root can be
                    // retargeted, anywhere in its chain, without touching any
                    // skill directory, so the change set is unknown.
                    // (`changed_paths` checks both commits; this checks the
                    // checkout.)
                    if let Some(subpath) = &source.subpath
                        && scope_has_symlink(&source.path, subpath)
                    {
                        return None;
                    }
                    let mut skills = Vec::new();
                    for source_ref in before.intersection(&after) {
                        // A skill whose directory cannot be placed in the checkout
                        // makes the change set unknown, never silently empty.
                        let path = skill_paths.get(source_ref)?;
                        let relative = checkout_relative(path, &source.path)?;
                        // A symlink leading out of the skill directory makes
                        // its content change where the diff cannot see it.
                        if !self_contained(path) {
                            return None;
                        }
                        if changed.iter().any(|changed| changed.starts_with(&relative)) {
                            skills.push(name(source_ref));
                        }
                    }
                    Some(skills)
                });
            Some(SourceUpdate {
                source: source.id.clone(),
                previous_commit: previous_commit.to_owned(),
                commit: commit.to_owned(),
                changed_skills,
                added: after.difference(&before).map(|r| name(r)).collect(),
                removed: before.difference(&after).map(|r| name(r)).collect(),
            })
        })
        .collect()
}

/// `path` relative to the checkout at `checkout`. The lock records the
/// checkout as configured, while a scoped root resolves through symlinks, so
/// a lexical match is tried first and then both paths canonicalized.
fn checkout_relative(path: &Path, checkout: &Path) -> Option<PathBuf> {
    if let Ok(relative) = path.strip_prefix(checkout) {
        return Some(relative.to_path_buf());
    }
    let path = std::fs::canonicalize(path).ok()?;
    let checkout = std::fs::canonicalize(checkout).ok()?;
    path.strip_prefix(checkout).ok().map(Path::to_path_buf)
}

/// Whether an entry on the way from the checkout to `subpath` is a symlink,
/// or cannot be inspected.
fn scope_has_symlink(checkout: &Path, subpath: &Path) -> bool {
    let mut entry = checkout.to_path_buf();
    subpath.components().any(|component| {
        entry.push(component);
        std::fs::symlink_metadata(&entry).map_or(true, |metadata| metadata.file_type().is_symlink())
    })
}

/// Whether every symlink under the skill directory `dir` stays inside it.
/// A directory too large to inspect counts as not self-contained.
fn self_contained(dir: &Path) -> bool {
    const MAX_ENTRIES: usize = 4096;
    let Ok(root) = std::fs::canonicalize(dir) else {
        return false;
    };
    let mut pending = vec![root.clone()];
    let mut seen = 0_usize;
    while let Some(current) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            return false;
        };
        for entry in entries {
            seen += 1;
            let Ok(entry) = entry else {
                return false;
            };
            if seen > MAX_ENTRIES {
                return false;
            }
            let Ok(file_type) = entry.file_type() else {
                return false;
            };
            if file_type.is_symlink() {
                if !std::fs::canonicalize(entry.path())
                    .is_ok_and(|target| target.starts_with(&root))
                {
                    return false;
                }
            } else if file_type.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    true
}

fn locked_skill_refs<'a>(lock: &'a UserLock, source_id: &str) -> BTreeSet<&'a str> {
    lock.active_skills
        .iter()
        .chain(&lock.pending_approval_skills)
        .chain(&lock.unlinked_skills)
        .filter(|skill| skill.source_id == source_id)
        .map(|skill| skill.source_ref.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::materialize::{
        MaterializeOperation, MaterializeOperationKind, MaterializeOperationStatus,
    };
    use crate::resolver::{ResolvedSkill, UnlinkedSkill, UnlinkedStatus};

    #[test]
    fn build_user_lock_should_sort_skills_and_materializations() {
        let resolution = Resolution {
            active_skills: vec![skill("team:b", "b"), skill("team:a", "a")],
            pending_approval_skills: Vec::new(),
            blocked_skills: Vec::new(),
            unlinked_skills: vec![UnlinkedSkill {
                skill: skill("team:c", "c"),
                status: UnlinkedStatus::Unlinked,
                reason: UnlinkedReason::Shadowed,
                shadowed_by: "team:a".to_owned(),
            }],
            diagnostics: Vec::new(),
        };
        let report = SyncReport {
            store: PathBuf::from("/store"),
            dry_run: false,
            linked_targets: 1,
            operations: vec![operation("/target/b"), operation("/target/a")],
            deliveries: Vec::new(),
            resolution: resolution.clone(),
            degraded_sources: Vec::new(),
            degraded_team_catalogs: Vec::new(),
            team_catalog_warnings: Vec::new(),
            inventory_warnings: Vec::new(),
            missing_commands: Vec::new(),
            unrefreshed_tracking_sources: Vec::new(),
            source_updates: Vec::new(),
            manifest_catalogs: Vec::new(),
            instruction_operations: Vec::new(),
            instruction_removal_operations: Vec::new(),
            unselected_catalogs: Vec::new(),
            installation_plan: None,
            hook_targets: Vec::new(),
            plugin_targets: Vec::new(),
            pending_blocking_audits: std::collections::BTreeSet::new(),
        };

        let lock = build_user_lock(&[], &resolution, Some(&report), None);

        assert_eq!(lock.active_skills[0].source_ref, "team:a");
        assert_eq!(
            lock.target_materializations[0].link_path,
            PathBuf::from("/target/a")
        );
        assert_eq!(lock.unlinked_skills[0].reason.as_deref(), Some("shadowed"));
    }

    #[test]
    fn compare_user_lock_should_report_active_drift() {
        let previous = UserLock {
            active_skills: vec![locked_skill("local:review")],
            ..UserLock::empty()
        };
        let current = UserLock {
            active_skills: vec![locked_skill("local:test")],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::ActiveRemoved)
        );
        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::ActiveAdded)
        );
    }

    #[test]
    fn compare_user_lock_should_report_prebuilt_artifact_drift() {
        let mut old = locked_skill("catalog:impeccable");
        old.delivery = Some(prebuilt_delivery("sha256:old"));
        let mut changed = old.clone();
        changed.delivery = Some(prebuilt_delivery("sha256:new"));
        let previous = UserLock {
            active_skills: vec![old],
            ..UserLock::empty()
        };
        let current = UserLock {
            active_skills: vec![changed],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(drift.iter().any(|entry| {
            entry.code == LockDriftCode::SkillDeliveryChanged
                && entry.subject == "catalog:impeccable"
        }));
    }

    #[test]
    fn compare_sources_should_report_source_commit_changed_when_commit_differs() {
        let previous = UserLock {
            sources: vec![locked_source("company", Some("aaaa"))],
            ..UserLock::empty()
        };
        let current = UserLock {
            sources: vec![locked_source("company", Some("bbbb"))],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::SourceCommitChanged
                    && entry.subject == "company")
        );
    }

    #[test]
    fn compare_sources_should_report_subpath_change() {
        let mut previous_source = locked_source("company", Some("aaaa"));
        previous_source.subpath = Some(PathBuf::from("tools/skills"));
        let mut current_source = previous_source.clone();
        current_source.subpath = Some(PathBuf::from("agent/skills"));
        let previous = UserLock {
            sources: vec![previous_source],
            ..UserLock::empty()
        };
        let current = UserLock {
            sources: vec![current_source],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);
        assert!(drift.iter().any(|entry| {
            entry.code == LockDriftCode::SourceSubpathChanged && entry.subject == "company"
        }));
    }

    #[test]
    fn compare_sources_should_ignore_catalog_checkout_commit_drift() {
        let previous = UserLock {
            sources: vec![LockedSource {
                id: "catalog".to_owned(),
                kind: SourceKind::Catalog,
                path: PathBuf::from("/catalog"),
                subpath: None,
                commit: Some("aaaa".to_owned()),
            }],
            ..UserLock::empty()
        };
        let current = UserLock {
            sources: vec![LockedSource {
                id: "catalog".to_owned(),
                kind: SourceKind::Catalog,
                path: PathBuf::from("/catalog"),
                subpath: None,
                commit: Some("bbbb".to_owned()),
            }],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .all(|entry| entry.code != LockDriftCode::SourceCommitChanged)
        );
    }

    #[test]
    fn compare_sources_should_report_source_kind_change() {
        let previous = UserLock {
            sources: vec![LockedSource {
                id: "source".to_owned(),
                kind: SourceKind::Catalog,
                path: PathBuf::from("/source"),
                subpath: None,
                commit: None,
            }],
            ..UserLock::empty()
        };
        let current = UserLock {
            sources: vec![LockedSource {
                id: "source".to_owned(),
                kind: SourceKind::Team,
                path: PathBuf::from("/source"),
                subpath: None,
                commit: Some("bbbb".to_owned()),
            }],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(drift.iter().any(|entry| {
            entry.code == LockDriftCode::SourceCommitChanged && entry.subject == "source"
        }));
    }

    #[test]
    fn compare_sources_should_report_source_removed_when_source_disappears() {
        let previous = UserLock {
            sources: vec![locked_source("company", Some("aaaa"))],
            ..UserLock::empty()
        };
        let current = UserLock::empty();

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::SourceRemoved
                    && entry.subject == "company")
        );
    }

    #[test]
    fn compare_sources_should_report_source_added_when_source_appears() {
        let previous = UserLock::empty();
        let current = UserLock {
            sources: vec![locked_source("company", Some("aaaa"))],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::SourceAdded
                    && entry.subject == "company")
        );
    }

    #[test]
    fn compare_user_lock_should_report_unlinked_added_when_skill_becomes_unlinked() {
        let previous = UserLock::empty();
        let current = UserLock {
            unlinked_skills: vec![locked_skill("company:review")],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::UnlinkedAdded
                    && entry.subject == "company:review")
        );
    }

    #[test]
    fn compare_user_lock_should_report_unlinked_removed_when_skill_stops_being_unlinked() {
        let previous = UserLock {
            unlinked_skills: vec![locked_skill("company:review")],
            ..UserLock::empty()
        };
        let current = UserLock::empty();

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::UnlinkedRemoved
                    && entry.subject == "company:review")
        );
    }

    #[test]
    fn compare_user_lock_should_report_materialization_change_for_same_source_skill() {
        let previous = UserLock {
            active_skills: vec![locked_skill("company:review")],
            ..UserLock::empty()
        };
        let mut renamed = locked_skill("company:review");
        renamed.slot_name = "company__review".to_owned();
        let current = UserLock {
            active_skills: vec![renamed],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(drift.iter().any(|entry| {
            entry.code == LockDriftCode::SkillMaterializationChanged
                && entry.subject == "company:review"
        }));
    }

    #[test]
    fn compare_user_lock_should_report_pending_approval_added_when_skill_becomes_pending() {
        let previous = UserLock::empty();
        let current = UserLock {
            pending_approval_skills: vec![locked_skill("company:review")],
            ..UserLock::empty()
        };

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::PendingApprovalAdded
                    && entry.subject == "company:review")
        );
    }

    #[test]
    fn compare_user_lock_should_report_pending_approval_removed_when_skill_stops_being_pending() {
        let previous = UserLock {
            pending_approval_skills: vec![locked_skill("company:review")],
            ..UserLock::empty()
        };
        let current = UserLock::empty();

        let drift = compare_user_lock(&previous, &current);

        assert!(
            drift
                .iter()
                .any(|entry| entry.code == LockDriftCode::PendingApprovalRemoved
                    && entry.subject == "company:review")
        );
    }

    #[test]
    fn source_updates_should_report_moved_sources_only() {
        let temp = tempfile::tempdir().unwrap();
        let checkout = std::fs::canonicalize(temp.path()).unwrap().join("store");
        std::fs::create_dir_all(checkout.join("kept")).unwrap();
        let source = |id: &str, commit: &str| LockedSource {
            id: id.to_owned(),
            kind: SourceKind::Team,
            path: checkout.clone(),
            subpath: None,
            commit: Some(commit.to_owned()),
        };
        let team_skill = |source_ref: &str| LockedSkill {
            source_id: "team".to_owned(),
            ..locked_skill(source_ref)
        };
        let previous = UserLock {
            sources: vec![source("team", "a"), source("steady", "s")],
            active_skills: vec![team_skill("team:kept"), team_skill("team:gone")],
            ..UserLock::default()
        };
        let current = UserLock {
            sources: vec![
                source("team", "b"),
                source("steady", "s"),
                source("fresh", "f"),
            ],
            active_skills: vec![team_skill("team:kept"), team_skill("team:new")],
            ..UserLock::default()
        };
        let resolution = Resolution {
            active_skills: vec![ResolvedSkill {
                path: checkout.join("kept"),
                ..skill("team:kept", "kept")
            }],
            pending_approval_skills: Vec::new(),
            unlinked_skills: Vec::new(),
            blocked_skills: Vec::new(),
            diagnostics: Vec::new(),
        };

        let updates = source_updates(&previous, &current, &resolution, |_, _, _| {
            Some(vec![PathBuf::from("kept/SKILL.md")])
        });
        assert_eq!(
            updates,
            vec![SourceUpdate {
                source: "team".to_owned(),
                previous_commit: "a".to_owned(),
                commit: "b".to_owned(),
                changed_skills: Some(vec!["kept".to_owned()]),
                added: vec!["new".to_owned()],
                removed: vec!["gone".to_owned()],
            }]
        );

        // Git could not compare the commits: the change set is unknown, not empty.
        let updates = source_updates(&previous, &current, &resolution, |_, _, _| None);
        assert_eq!(updates[0].changed_skills, None);
        assert_eq!(updates[0].added, vec!["new".to_owned()]);

        // A skill directory outside the recorded checkout cannot be mapped.
        let elsewhere = Resolution {
            active_skills: vec![ResolvedSkill {
                path: PathBuf::from("/elsewhere/kept"),
                ..skill("team:kept", "kept")
            }],
            ..resolution
        };
        let updates = source_updates(&previous, &current, &elsewhere, |_, _, _| {
            Some(vec![PathBuf::from("kept/SKILL.md")])
        });
        assert_eq!(updates[0].changed_skills, None);
    }

    #[test]
    fn source_updates_should_map_canonical_skill_paths_to_a_symlinked_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        std::fs::create_dir_all(real.join("checkout/team/kept")).unwrap();
        std::os::unix::fs::symlink(&real, temp.path().join("link")).unwrap();
        // The lock records the checkout through the symlink; a scoped root
        // resolves the skill directory to its canonical path.
        let checkout = temp.path().join("link/checkout");
        let kept = std::fs::canonicalize(real.join("checkout/team/kept")).unwrap();
        let source = |commit: &str| LockedSource {
            id: "team".to_owned(),
            kind: SourceKind::Team,
            path: checkout.clone(),
            subpath: Some(PathBuf::from("team")),
            commit: Some(commit.to_owned()),
        };
        let lock = |commit: &str| UserLock {
            sources: vec![source(commit)],
            active_skills: vec![LockedSkill {
                source_id: "team".to_owned(),
                ..locked_skill("team:kept")
            }],
            ..UserLock::default()
        };
        let resolution = Resolution {
            active_skills: vec![ResolvedSkill {
                path: kept,
                ..skill("team:kept", "kept")
            }],
            pending_approval_skills: Vec::new(),
            unlinked_skills: Vec::new(),
            blocked_skills: Vec::new(),
            diagnostics: Vec::new(),
        };
        let updates = source_updates(&lock("a"), &lock("b"), &resolution, |_, _, _| {
            Some(vec![PathBuf::from("team/kept/SKILL.md")])
        });
        assert_eq!(updates[0].changed_skills, Some(vec!["kept".to_owned()]));
    }

    #[test]
    fn source_updates_should_not_attribute_a_retargeted_scope_symlink() {
        let temp = tempfile::tempdir().unwrap();
        let checkout = std::fs::canonicalize(temp.path()).unwrap();
        for version in ["v1", "v2"] {
            std::fs::create_dir_all(checkout.join(version).join("kept")).unwrap();
        }
        // The scoped root `current` reaches `v2` through a chain of symlinks
        // inside the checkout: `current -> stable -> v2`.
        std::os::unix::fs::symlink("v2", checkout.join("stable")).unwrap();
        std::os::unix::fs::symlink("stable", checkout.join("current")).unwrap();
        let source = |commit: &str, subpath: &str| LockedSource {
            id: "team".to_owned(),
            kind: SourceKind::Team,
            path: checkout.clone(),
            subpath: Some(PathBuf::from(subpath)),
            commit: Some(commit.to_owned()),
        };
        let lock = |commit: &str, subpath: &str| UserLock {
            sources: vec![source(commit, subpath)],
            active_skills: vec![LockedSkill {
                source_id: "team".to_owned(),
                ..locked_skill("team:kept")
            }],
            ..UserLock::default()
        };
        let resolution = Resolution {
            active_skills: vec![ResolvedSkill {
                path: checkout.join("v2/kept"),
                ..skill("team:kept", "kept")
            }],
            pending_approval_skills: Vec::new(),
            unlinked_skills: Vec::new(),
            blocked_skills: Vec::new(),
            diagnostics: Vec::new(),
        };

        // Only the inner link `stable` moved, which no changed path under
        // `current` shows: the change set is unknown, not empty.
        for changed in [vec![PathBuf::from("stable")], Vec::new()] {
            let updates = source_updates(
                &lock("a", "current"),
                &lock("b", "current"),
                &resolution,
                |_, _, _| Some(changed.clone()),
            );
            assert_eq!(updates[0].changed_skills, None);
        }
        // Content behind a symlinked root is not attributed either.
        let updates = source_updates(
            &lock("a", "current"),
            &lock("b", "current"),
            &resolution,
            |_, _, _| Some(vec![PathBuf::from("v2/kept/SKILL.md")]),
        );
        assert_eq!(updates[0].changed_skills, None);

        // A root without a symlink on the way is attributed.
        let updates = source_updates(
            &lock("a", "v2"),
            &lock("b", "v2"),
            &resolution,
            |_, _, _| Some(vec![PathBuf::from("v2/kept/SKILL.md")]),
        );
        assert_eq!(updates[0].changed_skills, Some(vec!["kept".to_owned()]));

        // A symlink leading out of the skill directory hides its changes.
        std::fs::create_dir_all(checkout.join("shared")).unwrap();
        std::os::unix::fs::symlink("../../shared", checkout.join("v2/kept/shared")).unwrap();
        let updates = source_updates(
            &lock("a", "v2"),
            &lock("b", "v2"),
            &resolution,
            |_, _, _| Some(vec![PathBuf::from("shared/notes.md")]),
        );
        assert_eq!(updates[0].changed_skills, None);
    }

    fn skill(source_ref: &str, slot_name: &str) -> ResolvedSkill {
        ResolvedSkill {
            source_ref: source_ref.to_owned(),
            slot_name: slot_name.to_owned(),
            source_namespace: None,
            id: None,
            source_id: "team".to_owned(),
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

    fn operation(link_path: &str) -> MaterializeOperation {
        MaterializeOperation {
            kind: MaterializeOperationKind::Create,
            link_path: PathBuf::from(link_path),
            desired_path: Some(PathBuf::from("/store/skill")),
            status: MaterializeOperationStatus::Applied,
            reason: None,
        }
    }

    fn locked_skill(source_ref: &str) -> LockedSkill {
        LockedSkill {
            source_ref: source_ref.to_owned(),
            slot_name: source_ref
                .split_once(':')
                .map_or(source_ref, |(_, slot_name)| slot_name)
                .to_owned(),
            id: None,
            source_id: "local".to_owned(),
            source_kind: SourceKind::Local,
            delivery: None,
            reason: None,
        }
    }

    fn prebuilt_delivery(fingerprint: &str) -> SkillDelivery {
        SkillDelivery::Prebuilt {
            providers: [(
                "codex".to_owned(),
                crate::inventory::PrebuiltSkillArtifact {
                    path: PathBuf::from("/source/builds/codex/impeccable"),
                    fingerprint: fingerprint.to_owned(),
                },
            )]
            .into_iter()
            .collect(),
            universal_fallback: false,
            fallback_fingerprint: None,
            manifest_path: PathBuf::from("/source/skills/impeccable/DELIVERY.toml"),
        }
    }

    fn locked_source(id: &str, commit: Option<&str>) -> LockedSource {
        LockedSource {
            id: id.to_owned(),
            kind: SourceKind::Team,
            path: PathBuf::from(format!("/store/sources/{id}")),
            subpath: None,
            commit: commit.map(str::to_owned),
        }
    }

    #[test]
    fn awaits_sync_should_separate_recorded_changes_from_moved_content() {
        for code in [
            LockDriftCode::SourceAdded,
            LockDriftCode::SourceRemoved,
            LockDriftCode::ActiveAdded,
            LockDriftCode::ActiveRemoved,
            LockDriftCode::UnlinkedAdded,
            LockDriftCode::UnlinkedRemoved,
            LockDriftCode::PendingApprovalAdded,
            LockDriftCode::PendingApprovalRemoved,
            LockDriftCode::PluginAdded,
            LockDriftCode::PluginRemoved,
        ] {
            assert!(code.awaits_sync(), "{code} should wait for sync");
        }
        for code in [
            LockDriftCode::SourceCommitChanged,
            LockDriftCode::SourceSubpathChanged,
            LockDriftCode::SkillDeliveryChanged,
            LockDriftCode::SkillMaterializationChanged,
            LockDriftCode::PluginChanged,
        ] {
            assert!(!code.awaits_sync(), "{code} should stay lock drift");
        }
    }
}
