//! Aggregated, read-only-first review of portable plugin trust boundaries.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::audit::{self, AuditOptions};
use crate::error::{DaloError, DaloResult};
use crate::hook::HookTrustState;
use crate::plan::{InstallationPlan, PlanCompatibility, TargetComponentState};
use crate::plugin::{MemberRequirement, PluginComponentState, PluginDependencyState, PluginState};
use crate::store::{self, ApprovalRecord, StorePaths};
use crate::store_io::{self, Persist};
use crate::tool::ToolState;

/// Current machine-readable aggregated-review schema.
pub const PLUGIN_REVIEW_SCHEMA_VERSION: u32 = 2;

/// Whether this invocation can collect the displayed approval decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractiveApprovals {
    /// Interactive mode will prompt for individual decisions and a final commit.
    Available,
    /// JSON mode returns the review snapshot without prompting or granting approvals.
    SkippedInJsonMode,
}

/// One complete, inert review snapshot.
#[derive(Debug, Clone, Serialize)]
pub struct PluginReviewReport {
    /// Explicit review schema version.
    pub schema_version: u32,
    /// Canonical root selected by the user.
    pub root_plugin: String,
    /// Exact selected dependency closure, in canonical order.
    pub plugin_closure: Vec<ReviewPlugin>,
    /// The same typed target and projection facts exposed by `dalo plan`.
    pub installation_plan: InstallationPlan,
    /// Separately scoped trust decisions in deterministic display order.
    pub decisions: Vec<ReviewDecision>,
    /// Hash binding the displayed closure, contracts, and target mappings.
    pub review_token: String,
    /// Whether this invocation can collect the displayed approval decisions.
    pub interactive_approvals: InteractiveApprovals,
    /// Aggregated review never executes active components or mutates targets.
    pub read_only: bool,
}

/// Package provenance retained in the reviewed dependency closure.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewPlugin {
    /// Canonical plugin identity.
    pub source_ref: String,
    /// Complete authored package hash.
    pub package_hash: String,
    /// Effective passive closure hash.
    pub closure_hash: String,
    /// Current canonical state.
    pub state: PluginState,
    /// Deterministic blocking explanations.
    pub blocking_reasons: Vec<String>,
}

/// Stable trust-boundary vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecisionKind {
    /// Passive skill content, with a deterministic content audit.
    SkillContent,
    /// Independently activated canonical agent package.
    AgentActivation,
    /// Independently managed instruction recommendation; never approved here.
    InstructionRecommendation,
    /// Exact executable tool contract.
    ToolExecution,
    /// Exact hook event/effect contract.
    HookBinding,
}

impl std::fmt::Display for ReviewDecisionKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::SkillContent => "skill_content",
            Self::AgentActivation => "agent_activation",
            Self::InstructionRecommendation => "instruction_recommendation",
            Self::ToolExecution => "tool_execution",
            Self::HookBinding => "hook_binding",
        })
    }
}

/// State of one exact component boundary at snapshot time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecisionState {
    /// Exact existing approval remains valid and is reused.
    Reused,
    /// Exact displayed approval can be selected in this session.
    Pending,
    /// A prior identity approval exists but its hash-bound contract changed.
    Invalidated,
    /// Safety, audit, dependency, or availability prevents approval.
    Blocked,
    /// Target adapters cannot represent the component safely.
    Unsupported,
    /// Component is visible but intentionally not activated by plugin review.
    Inactive,
}

impl std::fmt::Display for ReviewDecisionState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Reused => "reused",
            Self::Pending => "pending",
            Self::Invalidated => "invalidated",
            Self::Blocked => "blocked",
            Self::Unsupported => "unsupported",
            Self::Inactive => "inactive",
        })
    }
}

/// One exact, separately approvable (or explicitly non-approvable) boundary.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewDecision {
    /// Stable session identity, also used by interactive prompts.
    pub id: String,
    /// Plugin that declares this component.
    pub plugin: String,
    /// Trust boundary.
    pub kind: ReviewDecisionKind,
    /// Required, optional, or recommended membership when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement: Option<MemberRequirement>,
    /// Source-qualified component identity.
    pub component: String,
    /// Exact content or contract hash, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// Existing approval scope; never source, author, organization, or wildcard.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_scope: Option<String>,
    /// Exact existing approval value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_value: Option<String>,
    /// Whether the exact current record already exists.
    pub approval_reused: bool,
    /// Current review state.
    pub state: ReviewDecisionState,
    /// Stable explanation, including invalidation causes.
    pub diagnostic: String,
    /// Component-specific security and behavior facts.
    pub facts: Vec<ReviewFact>,
    /// Per-target mappings and compatibility.
    pub targets: Vec<ReviewTargetFact>,
    /// Every stored identity spelling of an agent decision's package, so a
    /// new content-bound grant supersedes records under either spelling.
    #[serde(skip)]
    pub(crate) agent_identities: Vec<String>,
}

/// One stable label/value fact shown before a decision.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewFact {
    /// Stable fact label.
    pub label: String,
    /// Human- and machine-readable value.
    pub value: String,
}

/// Target-specific component mapping retained from the installation plan.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewTargetFact {
    /// Logical target ID.
    pub target: String,
    /// Effective target component state.
    pub state: TargetComponentState,
    /// Adapter compatibility result.
    pub compatibility: PlanCompatibility,
    /// Proposed native or portable representation.
    pub mapping: String,
    /// Selected authored fallback, when any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
}

/// Result of the explicit final transaction.
#[derive(Debug, Clone, Serialize)]
pub struct PluginReviewCommit {
    /// Root plugin whose snapshot was committed.
    pub root_plugin: String,
    /// Token verified immediately before the write.
    pub review_token: String,
    /// Exact separately scoped values added to the approval ledger.
    pub granted: Vec<ApprovalRecord>,
    /// Instruction packs globally enabled across linked targets in this review session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled_instructions: Vec<String>,
    /// Displayed pending decisions the user declined or skipped.
    pub declined: Vec<String>,
    /// Whether the approval ledger or global instruction set changed.
    pub changed: bool,
}

/// Build one deterministic review without executing tools, hooks, generators,
/// semantic reviewers, or provider mutations.
pub fn build(store_root: &Path, plugin_ref: &str) -> DaloResult<PluginReviewReport> {
    let paths = StorePaths::new(store_root.to_path_buf());
    let config = store::read_config(&paths)?;
    let approvals = store::read_approvals(&paths)?;
    let live = crate::resolver::resolve_from_config(&config, approvals.approvals.clone());
    let inventories = live
        .scans
        .iter()
        .filter_map(|scan| scan.inventory.clone())
        .collect::<Vec<_>>();
    let canonical = crate::plugin::normalize_plugin_reference(&config, &inventories, plugin_ref)
        .map_err(|reason| DaloError::StateError { reason })?;
    if !live
        .plugins
        .plugins
        .iter()
        .any(|plugin| plugin.source_ref == canonical)
    {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "plugin `{canonical}` is not selected; run `dalo plugin select {canonical}` first"
            ),
        });
    }
    let closure = dependency_closure(&live.plugins, &canonical);
    let mut plan = crate::plan::build_installation_plan(store_root, None)?;
    filter_plan(&mut plan, &closure);

    let plugin_closure = plan
        .canonical_plugins
        .plugins
        .iter()
        .map(|plugin| ReviewPlugin {
            source_ref: plugin.source_ref.clone(),
            package_hash: plugin.package_hash.clone(),
            closure_hash: plugin.closure_hash.clone(),
            state: plugin.state,
            blocking_reasons: plugin.blocking_reasons.clone(),
        })
        .collect::<Vec<_>>();
    let global_instructions = crate::instructions::globally_enabled_pack_refs(&config);
    let mut decisions = Vec::new();
    for plugin in &plan.canonical_plugins.plugins {
        for member in &plugin.members {
            decisions.push(member_decision(
                &paths,
                &plan,
                &inventories,
                &approvals.approvals,
                &global_instructions,
                &plugin.source_ref,
                member,
            ));
        }
    }
    for status in &plan.tools {
        decisions.push(tool_decision(&plan, &approvals.approvals, status));
    }
    for status in &plan.hooks {
        decisions.push(hook_decision(&plan, &approvals.approvals, status));
    }
    decisions.sort_by(|left, right| {
        left.plugin
            .cmp(&right.plugin)
            .then(left.kind.cmp(&right.kind))
            .then(left.component.cmp(&right.component))
    });
    let review_token = review_token(&canonical, &plugin_closure, &decisions, &plan)?;
    Ok(PluginReviewReport {
        schema_version: PLUGIN_REVIEW_SCHEMA_VERSION,
        root_plugin: canonical,
        plugin_closure,
        installation_plan: plan,
        decisions,
        review_token,
        interactive_approvals: InteractiveApprovals::Available,
        read_only: true,
    })
}

/// Commit an explicitly selected subset after rebuilding and matching the exact
/// review token. Approvals and any selected global instruction activations are
/// applied transactionally: on any failure, `approvals.toml`, `config.toml`,
/// `lock.toml`, and native instruction files are rolled back cleanly.
pub fn commit(
    store_root: &Path,
    plugin_ref: &str,
    expected_token: &str,
    selected: &BTreeSet<String>,
) -> DaloResult<PluginReviewCommit> {
    commit_with_io(
        store_root,
        plugin_ref,
        expected_token,
        selected,
        store::write_approvals,
        |paths, pack| crate::instructions::enable_pack_globally(paths, pack, false).map(|_| ()),
    )
}

fn commit_with_io<W, E>(
    store_root: &Path,
    plugin_ref: &str,
    expected_token: &str,
    selected: &BTreeSet<String>,
    mut write_approvals_fn: W,
    mut enable_instruction_fn: E,
) -> DaloResult<PluginReviewCommit>
where
    W: FnMut(&StorePaths, &store::ApprovalsFile) -> DaloResult<()>,
    E: FnMut(&StorePaths, &str) -> DaloResult<()>,
{
    let paths = StorePaths::new(store_root.to_path_buf());
    let current = build(store_root, plugin_ref)?;
    if current.review_token != expected_token {
        return Err(DaloError::StateError {
            reason: "plugin review changed after display; no approvals were granted—review again"
                .to_owned(),
        });
    }
    let pending = current
        .decisions
        .iter()
        .filter(|decision| {
            matches!(
                decision.state,
                ReviewDecisionState::Pending | ReviewDecisionState::Invalidated
            ) && decision.approval_value.is_some()
        })
        .map(|decision| (decision.id.as_str(), decision))
        .collect::<BTreeMap<_, _>>();
    for id in selected {
        if !pending.contains_key(id.as_str()) {
            return Err(DaloError::InvalidArgument {
                reason: format!("decision `{id}` was not shown as approvable; nothing was written"),
            });
        }
    }

    // Validate every selected boundary before preparing any inert tool bytes or
    // mutating any store or native instruction file.
    let mut instruction_packs = Vec::new();
    for id in selected {
        let decision = pending[id.as_str()];
        if decision.kind == ReviewDecisionKind::SkillContent {
            let report = audit::audit_target(
                &paths,
                &decision.component,
                &AuditOptions {
                    persist: false,
                    ..AuditOptions::default()
                },
            )?;
            if report.is_blocking()
                || decision.content_hash.as_deref() != Some(report.content_hash.as_str())
            {
                return Err(DaloError::AuditBlocked {
                    reason: format!(
                        "skill `{}` no longer matches its displayed non-blocking audit",
                        decision.component
                    ),
                });
            }
        }
        if decision.kind == ReviewDecisionKind::HookBinding {
            let hook = crate::hook::show(&paths, &decision.component)?;
            let tool_id = format!("tool:{}", hook.hook.tool_source_ref);
            if hook.tool_state != ToolState::Ready && !selected.contains(&tool_id) {
                return Err(DaloError::StateError {
                    reason: format!(
                        "hook `{}` requires its separately reviewed tool `{}`",
                        decision.component, hook.hook.tool_source_ref
                    ),
                });
            }
        }
        if decision.kind == ReviewDecisionKind::InstructionRecommendation {
            crate::instructions::enable_pack_globally(&paths, &decision.component, true)?;
            instruction_packs.push(decision.component.clone());
        }
    }
    let mut approvals = store::read_approvals(&paths)?;
    let mut granted = Vec::new();
    let mut tool_preparations = Vec::new();
    for id in selected {
        let decision = pending[id.as_str()];
        if decision.kind == ReviewDecisionKind::InstructionRecommendation {
            continue;
        }
        if decision.kind == ReviewDecisionKind::ToolExecution {
            let approval_value = decision
                .approval_value
                .as_deref()
                .expect("pending tool approval value");
            let contract_hash = decision
                .content_hash
                .as_deref()
                .expect("pending tool content hash");
            let pre_existing_stage = paths.tools_dir.join(contract_hash).exists();
            tool_preparations.push((
                decision.component.clone(),
                approval_value.to_owned(),
                pre_existing_stage,
            ));
        }
        let record = ApprovalRecord::granted(
            decision
                .approval_scope
                .clone()
                .expect("pending approval scope"),
            decision
                .approval_value
                .clone()
                .expect("pending approval value"),
        );
        if !approvals
            .approvals
            .iter()
            .any(|approval| approval.matches(&record))
        {
            if decision.kind == ReviewDecisionKind::AgentActivation {
                // One exact approval per agent: drop records bound to other
                // package content or written before content binding.
                approvals.approvals.retain(|approval| {
                    approval.scope != crate::agent::APPROVAL_SCOPE
                        || !decision.agent_identities.iter().any(|identity| {
                            identity == crate::agent::split_approval_value(&approval.value).0
                        })
                });
            }
            approvals.approvals.push(record.clone());
            granted.push(record);
        }
    }
    approvals.approvals.sort_by(|left, right| {
        left.scope
            .cmp(&right.scope)
            .then(left.value.cmp(&right.value))
    });

    let mut rollback = CommitRollback::capture(&paths, !instruction_packs.is_empty())?;
    let mut enabled_instructions = Vec::new();
    let transaction_result = (|| -> DaloResult<()> {
        for (component, approval_value, pre_existing_stage) in &tool_preparations {
            let staged = crate::tool::prepare_approval(&paths, component, approval_value)?;
            if !pre_existing_stage {
                rollback.created_dirs.push(staged);
            }
        }
        if !granted.is_empty() {
            write_approvals_fn(&paths, &approvals)?;
        }
        for pack in &instruction_packs {
            enable_instruction_fn(&paths, pack)?;
            enabled_instructions.push(pack.clone());
        }
        Ok(())
    })();
    if let Err(error) = transaction_result {
        if let Err(rollback_error) = rollback.restore() {
            return Err(DaloError::StateError {
                reason: format!(
                    "plugin review commit failed ({error}) and rollback also encountered an error ({rollback_error})"
                ),
            });
        }
        return Err(error);
    }

    let declined = pending
        .keys()
        .filter(|id| !selected.contains(**id))
        .map(|id| (*id).to_owned())
        .collect();
    Ok(PluginReviewCommit {
        root_plugin: current.root_plugin,
        review_token: expected_token.to_owned(),
        changed: !granted.is_empty() || !enabled_instructions.is_empty(),
        granted,
        enabled_instructions,
        declined,
    })
}

struct CommitRollback {
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
    created_dirs: Vec<PathBuf>,
}

impl CommitRollback {
    fn capture(paths: &StorePaths, include_instructions: bool) -> DaloResult<Self> {
        let mut tracked = BTreeSet::new();
        tracked.insert(paths.approvals_file.clone());
        if include_instructions {
            tracked.insert(paths.config_file.clone());
            tracked.insert(paths.lock_file.clone());
            let state = store::read_state(paths)?;
            let linked = crate::target::resolve_linked_instruction_files(&state.targets)?;
            for destination in linked.destinations {
                let physical = match fs::canonicalize(&destination.path) {
                    Ok(path) => path,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => destination.path,
                    Err(error) => return Err(error.into()),
                };
                tracked.insert(physical);
            }
        }
        let mut files = Vec::with_capacity(tracked.len());
        for path in tracked {
            let content = match fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            files.push((path, content));
        }
        Ok(Self {
            files,
            created_dirs: Vec::new(),
        })
    }

    fn restore(self) -> DaloResult<()> {
        let mut errors = Vec::new();
        for dir in self.created_dirs {
            if let Err(error) = remove_read_only_dir(&dir) {
                errors.push(format!("{}: {error}", dir.display()));
            }
        }
        for (path, original) in self.files {
            let result: Result<(), std::io::Error> = match original {
                Some(bytes) => {
                    if let Some(parent) = path.parent()
                        && let Err(error) = fs::create_dir_all(parent)
                    {
                        Err(error)
                    } else {
                        match store_io::write_atomic(
                            &path,
                            &bytes,
                            None,
                            Persist::Replace,
                            |_| Ok(()),
                            |error| error,
                        ) {
                            Ok(sync_result) => sync_result,
                            Err(error) => Err(error),
                        }
                    }
                }
                None => match fs::remove_file(&path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error),
                },
            };
            if let Err(error) = result {
                errors.push(format!("{}: {error}", path.display()));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(DaloError::StateError {
                reason: errors.join("; "),
            })
        }
    }
}

fn remove_read_only_dir(root: &Path) -> std::io::Result<()> {
    if !root.exists() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                        stack.push(path);
                    } else {
                        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
                    }
                }
            }
        }
    }
    match fs::remove_dir_all(root) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn dependency_closure(plugins: &crate::plugin::PluginResolution, root: &str) -> BTreeSet<String> {
    let mut closure = BTreeSet::new();
    let mut queue = VecDeque::from([root.to_owned()]);
    while let Some(identity) = queue.pop_front() {
        if !closure.insert(identity.clone()) {
            continue;
        }
        if let Some(plugin) = plugins
            .plugins
            .iter()
            .find(|plugin| plugin.source_ref == identity)
        {
            for dependency in &plugin.dependencies {
                if dependency.state == PluginDependencyState::Selected
                    && let Some(resolved) = &dependency.resolved_ref
                {
                    queue.push_back(resolved.clone());
                }
            }
        }
    }
    closure
}

fn filter_plan(plan: &mut InstallationPlan, closure: &BTreeSet<String>) {
    plan.canonical_plugins
        .plugins
        .retain(|plugin| closure.contains(&plugin.source_ref));
    plan.canonical_plugins.diagnostics.retain(|diagnostic| {
        closure.iter().any(|plugin| {
            diagnostic.subject == *plugin || diagnostic.subject.starts_with(&format!("{plugin}#"))
        })
    });
    plan.tools.retain(|status| {
        closure.iter().any(|plugin| {
            status
                .tool
                .source_ref
                .starts_with(&format!("{plugin}#tool:"))
        })
    });
    plan.hooks.retain(|status| {
        closure.iter().any(|plugin| {
            status
                .hook
                .source_ref
                .starts_with(&format!("{plugin}#hook:"))
        })
    });
    plan.native_plugins
        .retain(|report| closure.contains(&report.plugin));
    // A malformed package cannot be part of the resolved selected closure.
    // Keeping global warnings here would leak unrelated source inventory into
    // a root-specific review and make its JSON churn for unrelated plugins.
    plan.inventory_warnings.clear();
    let skill_slots = plan
        .canonical_plugins
        .plugins
        .iter()
        .flat_map(|plugin| &plugin.members)
        .filter(|member| member.reference.starts_with("skill:"))
        .filter_map(|member| member.resolved_ref.as_deref())
        .filter_map(|identity| identity.split_once(':').map(|(_, slot)| slot.to_owned()))
        .collect::<BTreeSet<_>>();
    for destination in &mut plan.destinations {
        let allowed_links = skill_slots
            .iter()
            .map(|slot| destination.path.join(slot))
            .collect::<BTreeSet<_>>();
        destination
            .portable_operations
            .retain(|operation| allowed_links.contains(&operation.link_path));
        for target in &mut destination.logical_targets {
            target
                .plugins
                .retain(|plugin| closure.contains(&plugin.source_ref));
        }
    }
}

fn member_decision(
    paths: &StorePaths,
    plan: &InstallationPlan,
    inventories: &[crate::inventory::SourceInventory],
    approvals: &[ApprovalRecord],
    global_instructions: &BTreeSet<String>,
    plugin: &str,
    member: &crate::plugin::ResolvedPluginMember,
) -> ReviewDecision {
    let component = member
        .resolved_ref
        .clone()
        .unwrap_or_else(|| format!("{plugin}#{}", member.reference));
    let (kind, scope) = if member.reference.starts_with("skill:") {
        (ReviewDecisionKind::SkillContent, Some("skill"))
    } else if member.reference.starts_with("agent:") {
        (ReviewDecisionKind::AgentActivation, Some("agent"))
    } else {
        (
            ReviewDecisionKind::InstructionRecommendation,
            Some("instruction"),
        )
    };
    let agent_record = (kind == ReviewDecisionKind::AgentActivation)
        .then(|| {
            inventories
                .iter()
                .flat_map(|inventory| &inventory.agents)
                .find(|agent| Some(&agent.source_ref) == member.resolved_ref.as_ref())
        })
        .flatten();
    // Agent approvals bind the exact reviewed package hash.
    let approval_value = match agent_record {
        Some(agent) => Some(crate::agent::approval_value(agent)),
        None => scope.and(member.resolved_ref.clone()),
    };
    // An agent approval is reused when any identity spelling of the package
    // (slot or stable ID) is bound to its current hash.
    let mut approval_reused = match agent_record {
        Some(agent) => approvals.iter().any(|record| {
            crate::agent::approval_names_agent(record, agent)
                && crate::agent::split_approval_value(&record.value).1
                    == Some(agent.content_hash.as_str())
        }),
        None => scope.is_some_and(|scope| {
            approval_value.as_ref().is_some_and(|value| {
                approvals
                    .iter()
                    .any(|record| record.scope == scope && record.value == *value)
            })
        }),
    };
    let mut content_hash = None;
    let mut facts = Vec::new();
    let mut diagnostic = format!("canonical component is {}", member.state);
    let mut state = match member.state {
        PluginComponentState::Active => ReviewDecisionState::Reused,
        PluginComponentState::PendingApproval => ReviewDecisionState::Pending,
        PluginComponentState::Inactive | PluginComponentState::Available => {
            ReviewDecisionState::Inactive
        }
        PluginComponentState::Shadowed
        | PluginComponentState::Blocked
        | PluginComponentState::Missing
        | PluginComponentState::Ambiguous => ReviewDecisionState::Blocked,
    };
    if kind == ReviewDecisionKind::SkillContent && member.resolved_ref.is_some() {
        match audit::audit_target(
            paths,
            &component,
            &AuditOptions {
                persist: false,
                ..AuditOptions::default()
            },
        ) {
            Ok(audit) => {
                content_hash = Some(audit.content_hash.clone());
                facts.push(fact(
                    "audit_status",
                    format!("{:?}", audit.status).to_ascii_lowercase(),
                ));
                facts.push(fact(
                    "audit_coverage",
                    format!("{:?}", audit.coverage).to_ascii_lowercase(),
                ));
                facts.push(fact("audit_findings", audit.static_findings.len()));
                if audit.is_blocking() {
                    state = ReviewDecisionState::Blocked;
                    diagnostic =
                        "deterministic content audit has unaccepted blocking findings".to_owned();
                }
            }
            Err(error) => {
                state = ReviewDecisionState::Blocked;
                diagnostic = format!("content audit failed: {error}");
            }
        }
        if let Some(compatibility) = inventories
            .iter()
            .flat_map(|inventory| &inventory.skills)
            .find(|skill| skill.source_ref == component)
            .and_then(|skill| skill.compatibility.as_deref())
        {
            facts.push(fact("compatibility", compatibility));
        }
    } else if kind == ReviewDecisionKind::AgentActivation {
        if let Some(agent) = agent_record {
            content_hash = Some(agent.content_hash.clone());
            if state == ReviewDecisionState::Pending
                && approvals
                    .iter()
                    .any(|record| crate::agent::approval_names_agent(record, agent))
            {
                state = ReviewDecisionState::Invalidated;
                diagnostic = "agent package changed since approval, or its approval predates content binding".to_owned();
            }
            facts.push(fact("description", &agent.description));
            facts.push(fact("required_skills", agent.skills.join(",")));
            facts.push(fact(
                "targets",
                agent
                    .targets
                    .clone()
                    .unwrap_or_else(|| vec!["all".to_owned()])
                    .join(","),
            ));
            facts.push(fact("support_files", agent.has_support_files));
        }
    } else {
        facts.push(fact(
            "activation",
            "enables instruction pack globally across linked targets on commit (Dalo 2.0)",
        ));
        let globally_active = member
            .resolved_ref
            .as_deref()
            .is_some_and(|identity| global_instructions.contains(identity));
        if member.resolved_ref.is_some() {
            match crate::instructions::preview_pack_for_global_review(paths, &component) {
                Ok(preview) => {
                    content_hash = Some(preview.content_hash);
                    let destinations = if preview.display_destinations.is_empty() {
                        "none (will apply when a target with a native instruction file is linked)"
                            .to_owned()
                    } else {
                        preview.display_destinations.join(", ")
                    };
                    facts.push(fact("destinations", destinations));
                    if !preview.skipped_targets.is_empty() {
                        facts.push(fact(
                            "skipped_targets",
                            preview
                                .skipped_targets
                                .iter()
                                .map(|skipped| skipped.target_id.as_str())
                                .collect::<Vec<_>>()
                                .join(", "),
                        ));
                    }
                    if !preview.file_scoped_targets.is_empty() {
                        facts.push(fact(
                            "file_scoped_bindings",
                            preview
                                .file_scoped_targets
                                .iter()
                                .map(|path| crate::status::compact_human_path(path))
                                .collect::<Vec<_>>()
                                .join(", "),
                        ));
                    }
                    facts.push(fact("content", compact_instruction_preview(&preview.body)));
                    if globally_active {
                        approval_reused = true;
                        state = ReviewDecisionState::Reused;
                    } else {
                        state = ReviewDecisionState::Pending;
                    }
                }
                Err(error) => {
                    state = ReviewDecisionState::Blocked;
                    diagnostic = format!("instruction pack could not be inspected: {error}");
                }
            }
        } else {
            state = ReviewDecisionState::Blocked;
        }
    }
    let targets = target_facts(plan, plugin, &member.reference, &component);
    ReviewDecision {
        id: format!("{}:{component}", kind_id(kind)),
        plugin: plugin.to_owned(),
        kind,
        requirement: Some(member.requirement),
        component,
        content_hash,
        approval_scope: scope.map(str::to_owned),
        approval_value,
        approval_reused,
        state,
        diagnostic,
        facts,
        targets,
        agent_identities: agent_record
            .map(crate::agent::approval_identities)
            .unwrap_or_default(),
    }
}

fn tool_decision(
    plan: &InstallationPlan,
    approvals: &[ApprovalRecord],
    status: &crate::tool::ToolStatusReport,
) -> ReviewDecision {
    let reused = approvals.iter().any(|record| {
        record.scope == crate::tool::APPROVAL_SCOPE && record.value == status.approval_value
    });
    let state = match status.state {
        ToolState::Ready => ReviewDecisionState::Reused,
        ToolState::PendingApproval | ToolState::Revoked => ReviewDecisionState::Pending,
        ToolState::HashDrift => ReviewDecisionState::Invalidated,
        ToolState::PlatformMismatch
        | ToolState::RuntimeMissing
        | ToolState::ApprovedNotStaged
        | ToolState::AuditFailure => ReviewDecisionState::Blocked,
    };
    let plugin = status
        .tool
        .source_ref
        .split_once("#tool:")
        .map_or("", |(plugin, _)| plugin)
        .to_owned();
    ReviewDecision {
        id: format!("tool:{}", status.tool.source_ref),
        plugin: plugin.clone(),
        kind: ReviewDecisionKind::ToolExecution,
        requirement: None,
        component: status.tool.source_ref.clone(),
        content_hash: Some(status.tool.contract_hash.clone()),
        approval_scope: Some(crate::tool::APPROVAL_SCOPE.to_owned()),
        approval_value: Some(status.approval_value.clone()),
        approval_reused: reused,
        agent_identities: Vec::new(),
        state,
        diagnostic: status.diagnostic.clone(),
        facts: vec![
            fact("entry", &status.tool.entry),
            fact(
                "runtime",
                format!("{:?}", status.tool.runtime).to_ascii_lowercase(),
            ),
            fact("capabilities", format!("{:?}", status.tool.capabilities)),
            fact("environment", status.tool.env.join(",")),
            fact("closure_files", status.tool.files.len()),
        ],
        targets: target_facts(
            plan,
            &plugin,
            &status.tool.source_ref,
            &status.tool.source_ref,
        ),
    }
}

fn hook_decision(
    plan: &InstallationPlan,
    approvals: &[ApprovalRecord],
    status: &crate::hook::HookStatusReport,
) -> ReviewDecision {
    let reused = approvals.iter().any(|record| {
        record.scope == crate::hook::APPROVAL_SCOPE && record.value == status.approval_value
    });
    let state = match status.state {
        HookTrustState::Ready => ReviewDecisionState::Reused,
        HookTrustState::PendingApproval => ReviewDecisionState::Pending,
        HookTrustState::HashDrift => ReviewDecisionState::Invalidated,
        // The referenced tool may be approved in the same final transaction.
        HookTrustState::ToolUnavailable if !reused => ReviewDecisionState::Pending,
        HookTrustState::ToolUnavailable => ReviewDecisionState::Blocked,
    };
    let plugin = status
        .hook
        .source_ref
        .split_once("#hook:")
        .map_or("", |(plugin, _)| plugin)
        .to_owned();
    let descriptor = &status.hook.descriptor;
    ReviewDecision {
        id: format!("hook:{}", status.hook.source_ref),
        plugin: plugin.clone(),
        kind: ReviewDecisionKind::HookBinding,
        requirement: Some(match descriptor.requirement {
            crate::hook::HookRequirement::Required => MemberRequirement::Required,
            crate::hook::HookRequirement::Optional => MemberRequirement::Optional,
        }),
        component: status.hook.source_ref.clone(),
        content_hash: Some(status.hook.contract_hash.clone()),
        approval_scope: Some(crate::hook::APPROVAL_SCOPE.to_owned()),
        approval_value: Some(status.approval_value.clone()),
        approval_reused: reused,
        agent_identities: Vec::new(),
        state,
        diagnostic: status.diagnostic.clone(),
        facts: vec![
            fact("tool", &status.hook.tool_source_ref),
            fact(
                "event",
                format!("{:?}/{:?}", descriptor.subject, descriptor.phase),
            ),
            fact(
                "effect",
                format!("{:?}", descriptor.effect).to_ascii_lowercase(),
            ),
            fact("matcher", format!("{:?}", descriptor.matcher.tool_names)),
            fact("timeout_ms", descriptor.timeout_ms),
            fact(
                "failure_policy",
                format!("{:?}", descriptor.failure_policy).to_ascii_lowercase(),
            ),
            fact("bindings", descriptor.bindings.len()),
        ],
        targets: target_facts(
            plan,
            &plugin,
            &status.hook.source_ref,
            &status.hook.source_ref,
        ),
    }
}

pub(crate) fn format_quoted_tokens(values: &[String]) -> String {
    if values.is_empty() {
        return "none".to_owned();
    }
    values
        .iter()
        .map(|value| format!("\"{}\"", escape_display_token(value)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn escape_display_token(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            character if character.is_control() => {
                escaped.push_str(&format!("\\u{{{:x}}}", character as u32));
            }
            character => escaped.push(character),
        }
    }
    escaped
}

fn target_facts(
    plan: &InstallationPlan,
    plugin: &str,
    authored_reference: &str,
    component: &str,
) -> Vec<ReviewTargetFact> {
    let mut facts = Vec::new();
    for destination in &plan.destinations {
        for target in &destination.logical_targets {
            if let Some(plugin_plan) = target
                .plugins
                .iter()
                .find(|candidate| candidate.source_ref == plugin)
            {
                for candidate in &plugin_plan.components {
                    if candidate.reference == authored_reference || candidate.reference == component
                    {
                        facts.push(ReviewTargetFact {
                            target: target.id.clone(),
                            state: candidate.state,
                            compatibility: candidate.compatibility,
                            mapping: candidate.proposed_artifact.clone(),
                            fallback: candidate.selected_fallback.clone(),
                        });
                    }
                }
            }
        }
    }
    facts.sort_by(|left, right| left.target.cmp(&right.target));
    facts.dedup_by(|left, right| left.target == right.target);
    facts
}

fn fact(label: &str, value: impl ToString) -> ReviewFact {
    ReviewFact {
        label: label.to_owned(),
        value: value.to_string(),
    }
}

const fn kind_id(kind: ReviewDecisionKind) -> &'static str {
    match kind {
        ReviewDecisionKind::SkillContent => "skill",
        ReviewDecisionKind::AgentActivation => "agent",
        ReviewDecisionKind::InstructionRecommendation => "instruction",
        ReviewDecisionKind::ToolExecution => "tool",
        ReviewDecisionKind::HookBinding => "hook",
    }
}

fn review_token(
    root: &str,
    plugins: &[ReviewPlugin],
    decisions: &[ReviewDecision],
    plan: &InstallationPlan,
) -> DaloResult<String> {
    let decision_facts = decisions
        .iter()
        .map(|decision| {
            let targets = decision
                .targets
                .iter()
                .map(|target| {
                    let mapping = if decision.kind == ReviewDecisionKind::ToolExecution {
                        decision
                            .content_hash
                            .as_ref()
                            .map(|hash| format!("immutable tool root sha256:{hash}"))
                    } else {
                        Some(target.mapping.clone())
                    };
                    serde_json::json!({
                        "target": target.target,
                        "state": target.state,
                        "compatibility": target.compatibility,
                        "mapping": mapping,
                        "fallback": target.fallback,
                    })
                })
                .collect::<Vec<_>>();
            serde_json::json!({
                "id": decision.id,
                "plugin": decision.plugin,
                "kind": decision.kind,
                "requirement": decision.requirement,
                "component": decision.component,
                "content_hash": decision.content_hash,
                "approval_scope": decision.approval_scope,
                "approval_value": decision.approval_value,
                "approval_reused": decision.approval_reused,
                "state": decision.state,
                "facts": decision.facts,
                "targets": targets,
            })
        })
        .collect::<Vec<_>>();
    let target_facts = plan
        .destinations
        .iter()
        .map(|destination| {
            let logical_targets = destination
                .logical_targets
                .iter()
                .map(|target| {
                    let plugins = target
                        .plugins
                        .iter()
                        .map(|plugin| {
                            let components = plugin
                                .components
                                .iter()
                                .map(|component| {
                                    serde_json::json!({
                                        "reference": component.reference,
                                        "requirement": component.requirement,
                                        "canonical_state": component.canonical_state,
                                        "state": component.state,
                                        "compatibility": component.compatibility,
                                        "authored_fallback": component.authored_fallback,
                                        "selected_fallback": component.selected_fallback,
                                        "blocker": component.blocker,
                                    })
                                })
                                .collect::<Vec<_>>();
                            serde_json::json!({
                                "source_ref": plugin.source_ref,
                                "state": plugin.state,
                                "compatibility": plugin.compatibility,
                                "dependencies": plugin.dependencies,
                                "components": components,
                                "blockers": plugin.blockers,
                            })
                        })
                        .collect::<Vec<_>>();
                    serde_json::json!({
                        "id": target.id,
                        "verification_baseline": target.verification_baseline,
                        "plugins": plugins,
                    })
                })
                .collect::<Vec<_>>();
            serde_json::json!({
                "path": destination.path,
                "logical_targets": logical_targets,
            })
        })
        .collect::<Vec<_>>();
    let native_facts = plan
        .native_plugins
        .iter()
        .map(|projection| {
            let components = projection
                .components
                .iter()
                .map(|component| {
                    serde_json::json!({
                        "identity": component.identity,
                        "kind": component.kind,
                        "native_path": component.native_path,
                        "content_hash": component.content_hash,
                    })
                })
                .collect::<Vec<_>>();
            serde_json::json!({
                "target": projection.target,
                "plugin": projection.plugin,
                "native_name": projection.native_name,
                "path": projection.path,
                "adapter_baseline": projection.adapter_baseline,
                "state": projection.state,
                "components": components,
            })
        })
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&(root, plugins, decision_facts, target_facts, native_facts))?;
    let digest = Sha256::digest(bytes);
    Ok(format!(
        "sha256:{}",
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    ))
}

fn compact_instruction_preview(body: &str) -> String {
    const MAX_PREVIEW_CHARS: usize = 400;
    let trimmed = body.trim();
    if trimmed.chars().count() <= MAX_PREVIEW_CHARS {
        return trimmed.to_owned();
    }
    let prefix: String = trimmed.chars().take(MAX_PREVIEW_CHARS).collect();
    format!("{prefix}... ({} bytes total)", trimmed.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::StorePaths;
    use tempfile::TempDir;

    fn setup_plugin_with_agent_and_two_instructions(
        temp: &TempDir,
    ) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let store = temp.path().join("store");
        let codex_home = temp.path().join("codex");
        let codex_skills = codex_home.join("skills");
        let claude_dir = temp.path().join("claude");
        let claude_skills = claude_dir.join("skills");
        fs::create_dir_all(&codex_skills).unwrap();
        fs::create_dir_all(&claude_skills).unwrap();

        store::init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store.clone());

        // Write two local instruction packs and a plugin with a pending tool + two instruction packs.
        fs::write(
            paths.local_instructions_dir.join("alpha.md"),
            "Alpha rule.\n",
        )
        .unwrap();
        fs::write(paths.local_instructions_dir.join("beta.md"), "Beta rule.\n").unwrap();
        let plugin_dir = paths.local_dir.join("plugins/combo");
        fs::create_dir_all(plugin_dir.join("bin")).unwrap();
        let tool_path = plugin_dir.join("bin/check");
        fs::write(&tool_path, "#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tool_path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(
            plugin_dir.join("PLUGIN.toml"),
            r#"schema_version = 1
[plugin]
name = "combo"
description = "Plugin with local instructions and a tool"
members = [
  { ref = "instruction:alpha", requirement = "recommended" },
  { ref = "instruction:beta", requirement = "recommended" },
]

[[tool]]
schema_version = 1
id = "check"
entry = "bin/check"
runtime = "executable"
platforms = ["macos", "linux"]
argv = []
cwd = "tool_root"
capabilities = ["filesystem_read"]
availability = "required"
"#,
        )
        .unwrap();

        let mut config = store::read_config(&paths).unwrap();
        config.plugins.direct.push("local:combo".to_owned());
        store::write_config(&paths, &config).unwrap();

        crate::target::link_named_target(
            &store,
            "codex",
            Some(&codex_skills),
            Some("test-codex"),
            false,
        )
        .unwrap();
        crate::target::link_named_target(
            &store,
            "claude",
            Some(&claude_skills),
            Some("test-claude"),
            false,
        )
        .unwrap();

        // Pre-populate codex AGENTS.md with user prose to verify rollback restores existing files
        // while removing newly created claude CLAUDE.md.
        let codex_agents = codex_home.join("AGENTS.md");
        fs::write(&codex_agents, "# My existing notes\n").unwrap();
        let claude_md = claude_dir.join("CLAUDE.md");

        (store, codex_agents, claude_md, paths.local_instructions_dir)
    }

    #[test]
    fn plugin_review_rolls_back_all_files_when_approval_or_instruction_write_fails() {
        let temp = TempDir::new().unwrap();
        let (store, codex_agents, claude_md, _) =
            setup_plugin_with_agent_and_two_instructions(&temp);
        let paths = StorePaths::new(store.clone());

        let report = build(&store, "local:combo").unwrap();
        // Verify instruction decisions expose content hash, content, and destinations.
        let alpha = report
            .decisions
            .iter()
            .find(|d| d.id == "instruction:local:alpha")
            .expect("alpha decision");
        assert!(alpha.content_hash.is_some());
        assert!(
            alpha
                .facts
                .iter()
                .any(|f| f.label == "destinations" && f.value.contains("AGENTS.md"))
        );
        assert!(
            alpha
                .facts
                .iter()
                .any(|f| f.label == "content" && f.value.contains("Alpha rule."))
        );

        let selected = BTreeSet::from([
            "tool:local:combo#tool:check".to_owned(),
            "instruction:local:alpha".to_owned(),
            "instruction:local:beta".to_owned(),
        ]);

        let approvals_before = fs::read(&paths.approvals_file).unwrap();
        let config_before = fs::read(&paths.config_file).unwrap();
        let lock_before = fs::read(&paths.lock_file).unwrap();
        let codex_before = fs::read(&codex_agents).unwrap();
        assert!(!claude_md.exists());

        // 1. Failure while writing approvals.toml leaves every file untouched.
        let err = commit_with_io(
            &store,
            "local:combo",
            &report.review_token,
            &selected,
            |_, _| {
                Err(DaloError::StateError {
                    reason: "injected approvals write failure".to_owned(),
                })
            },
            |paths, pack| crate::instructions::enable_pack_globally(paths, pack, false).map(|_| ()),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("injected approvals write failure"),
            "unexpected error: {err}"
        );
        assert_eq!(fs::read(&paths.approvals_file).unwrap(), approvals_before);
        assert_eq!(fs::read(&paths.config_file).unwrap(), config_before);
        assert_eq!(fs::read(&paths.lock_file).unwrap(), lock_before);
        assert_eq!(fs::read(&codex_agents).unwrap(), codex_before);
        assert!(!claude_md.exists());

        // 2. Failure on the second instruction pack AFTER approvals.toml and the first
        // instruction pack wrote config.toml, lock.toml, AGENTS.md, and CLAUDE.md
        // rolls back ALL of them cleanly.
        let mut enabled_count = 0usize;
        let err = commit_with_io(
            &store,
            "local:combo",
            &report.review_token,
            &selected,
            store::write_approvals,
            |paths, pack| {
                enabled_count += 1;
                if enabled_count == 2 {
                    return Err(DaloError::StateError {
                        reason: "injected second pack write failure".to_owned(),
                    });
                }
                crate::instructions::enable_pack_globally(paths, pack, false).map(|_| ())
            },
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("injected second pack write failure"),
            "unexpected error: {err}"
        );
        assert_eq!(enabled_count, 2);
        assert_eq!(fs::read(&paths.approvals_file).unwrap(), approvals_before);
        assert_eq!(fs::read(&paths.config_file).unwrap(), config_before);
        assert_eq!(fs::read(&paths.lock_file).unwrap(), lock_before);
        assert_eq!(fs::read(&codex_agents).unwrap(), codex_before);
        assert!(!claude_md.exists());
    }

    #[test]
    fn plugin_review_rejects_commit_when_instruction_content_changes_after_display() {
        let temp = TempDir::new().unwrap();
        let (store, codex_agents, claude_md, instructions_dir) =
            setup_plugin_with_agent_and_two_instructions(&temp);
        let paths = StorePaths::new(store.clone());

        let report = build(&store, "local:combo").unwrap();
        // Mutate the instruction pack after display.
        fs::write(instructions_dir.join("alpha.md"), "Tampered rule.\n").unwrap();

        let selected = BTreeSet::from(["instruction:local:alpha".to_owned()]);
        let err = commit(&store, "local:combo", &report.review_token, &selected).unwrap_err();
        assert!(err.to_string().contains("changed after display"));
        assert!(!claude_md.exists());
        assert_eq!(
            fs::read_to_string(&codex_agents).unwrap(),
            "# My existing notes\n"
        );
        assert!(
            store::read_config(&paths)
                .unwrap()
                .instructions
                .global
                .is_empty()
        );
    }

    #[test]
    fn file_scoped_instruction_binding_does_not_satisfy_global_plugin_activation() {
        let temp = TempDir::new().unwrap();
        let (store, _, _, _) = setup_plugin_with_agent_and_two_instructions(&temp);
        let paths = StorePaths::new(store.clone());
        let project_agents = temp.path().join("repo/AGENTS.md");
        fs::create_dir_all(project_agents.parent().unwrap()).unwrap();
        fs::write(&project_agents, "# Project\n").unwrap();

        // Enable `alpha` ONLY for an explicit project file, not globally.
        crate::instructions::enable_pack(&paths, "alpha", &project_agents, false).unwrap();
        assert!(
            store::read_config(&paths)
                .unwrap()
                .instructions
                .global
                .is_empty()
        );

        // Plan must keep `instruction:alpha` Inactive, and plugin review must keep it Pending.
        let plan = crate::plan::build_installation_plan(&store, None).unwrap();
        let plugin = plan
            .canonical_plugins
            .plugins
            .iter()
            .find(|p| p.source_ref == "local:combo")
            .unwrap();
        let alpha_member = plugin
            .members
            .iter()
            .find(|m| m.reference == "instruction:alpha")
            .unwrap();
        assert_eq!(alpha_member.state, PluginComponentState::Inactive);

        let review = build(&store, "local:combo").unwrap();
        let alpha_decision = review
            .decisions
            .iter()
            .find(|d| d.id == "instruction:local:alpha")
            .unwrap();
        assert_eq!(alpha_decision.state, ReviewDecisionState::Pending);
        assert!(!alpha_decision.approval_reused);
        assert!(
            alpha_decision
                .facts
                .iter()
                .any(|f| f.label == "file_scoped_bindings" && f.value.contains("AGENTS.md"))
        );

        // Once enabled globally, both plan and plugin review mark it Active / Reused.
        crate::instructions::enable_pack_globally(&paths, "alpha", false).unwrap();
        let plan_after = crate::plan::build_installation_plan(&store, None).unwrap();
        let alpha_after = plan_after
            .canonical_plugins
            .plugins
            .iter()
            .find(|p| p.source_ref == "local:combo")
            .unwrap()
            .members
            .iter()
            .find(|m| m.reference == "instruction:alpha")
            .unwrap();
        assert_eq!(alpha_after.state, PluginComponentState::Active);

        let review_after = build(&store, "local:combo").unwrap();
        let alpha_review_after = review_after
            .decisions
            .iter()
            .find(|d| d.id == "instruction:local:alpha")
            .unwrap();
        assert_eq!(alpha_review_after.state, ReviewDecisionState::Reused);
        assert!(alpha_review_after.approval_reused);
    }
}
