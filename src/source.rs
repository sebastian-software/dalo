//! Source definitions and source operations.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::{self, AuditReport};
use crate::catalog::{self, SourceLock};
use crate::config::UserConfig;
use crate::error::{DaloError, DaloResult};
use crate::git;
use crate::inventory::InventoryWarning;
use crate::materialize::MaterializeOperationKind;
use crate::store::{self, ApprovalsFile, StorePaths};

/// Maximum length of a source ID, matching portable filesystem component limits.
pub const MAX_SOURCE_ID_LENGTH: usize = 128;
/// Error detail for an invalid source ID.
pub const SOURCE_ID_REQUIREMENTS: &str = "source ids must be at most 128 characters; they must be non-empty, not `.`/`..`, and only contain `[A-Za-z0-9._-]`";
/// Error detail for an invalid source namespace.
pub const SOURCE_NAMESPACE_REQUIREMENTS: &str = "source namespaces must be portable skill names: lowercase ASCII letters, digits, `-`, `_`, or `.`, without leading or trailing dots";

/// Source kind supported by the V1 config schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// Private local source in the dalo store.
    Local,
    /// Git-backed team source.
    Team,
    /// Git-backed catalog source: a multi-skill repository whose skills are
    /// individually selected rather than taken wholesale.
    Catalog,
}

impl SourceKind {
    /// Lowercase label matching the serialized form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Team => "team",
            Self::Catalog => "catalog",
        }
    }
}

impl std::fmt::Display for SourceKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Source entry in the user configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    /// Stable source ID.
    pub id: String,
    /// Source kind.
    pub kind: SourceKind,
    /// Local checkout path.
    pub path: PathBuf,
    /// Optional directory inside a Git checkout that contains this source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<PathBuf>,
    /// Source priority. Lower numbers win.
    pub priority: i32,
    /// Optional prefix applied to every skill materialized from this source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Whether the source participates in resolution.
    pub enabled: bool,
    /// Whether this source is configured as trusted.
    ///
    /// Trust approves the source's resolved skills and, outside project
    /// stores, its instruction packs. It never approves agents, tools, hooks,
    /// or generated deliveries, which need their own exact approval records.
    /// In a project store, install sets it from the declaration's approval
    /// mode, and project resolution bounds it to the declared selections and
    /// their required closure; see `resolver::restrict_to_declared_closure`.
    pub trusted: bool,
    /// Optional Git URL for team sources.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Optional requested ref for team sources and branch-tracking catalogs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Update policy, such as `track`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_policy: Option<String>,
    /// Persisted selected skill references for a catalog source. Each entry is a
    /// stable frontmatter ID, a slot name, or a catalog-relative path. The
    /// source-qualified form accepted by `source select` is normalized before
    /// storage. Always empty for non-catalog sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selection: Vec<String>,
    /// Team source whose `dalo.toml` declaration manages this source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_by: Option<String>,
    /// Revision requested by the declaring team manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_ref: Option<String>,
}

/// Non-skill stack assets discovered in a source checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SourceStackAssets {
    /// Instruction packs under `instructions/*.md`.
    pub instruction_packs: usize,
    /// Canonical agent packages under `agents/`.
    pub agents: usize,
    /// Portable plugin packages under `plugins/`.
    pub plugins: usize,
    /// MCP server definitions under `servers/*.toml`.
    pub mcp_servers: usize,
}

impl SourceStackAssets {
    /// Return whether no non-skill stack assets were found.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.instruction_packs == 0
            && self.agents == 0
            && self.plugins == 0
            && self.mcp_servers == 0
    }
}

/// Source add report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceAddReport {
    /// Added source.
    pub source: SourceConfig,
    /// Whether the command ran as dry-run.
    pub dry_run: bool,
    /// Deterministic preflight reports for every discovered skill.
    pub audits: Vec<AuditReport>,
    /// Non-fatal inventory warnings for skipped or invalid skills.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inventory_warnings: Vec<InventoryWarning>,
    /// Non-skill stack assets discovered in the checkout (MCP servers, instruction packs, agents, plugins).
    #[serde(default, skip_serializing_if = "SourceStackAssets::is_empty")]
    pub stack_assets: SourceStackAssets,
}

/// Tracking source that could not be refreshed during sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackingSourceRefreshFailure {
    /// Configured source ID.
    pub id: String,
    /// Local checkout path.
    pub path: PathBuf,
    /// Actionable refresh failure detail.
    pub reason: String,
    /// Whether the refresh failed only because Git is not installed or not
    /// on `PATH`.
    pub git_missing: bool,
}

/// Source list report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceListReport {
    /// Configured sources.
    pub sources: Vec<SourceListEntry>,
}

/// One source plus read-only provenance assembled from config, lock, and Git.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceListEntry {
    /// Existing source configuration fields remain at the top level for JSON
    /// compatibility.
    #[serde(flatten)]
    pub source: SourceConfig,
    /// Origin and pin information.
    pub provenance: SourceProvenance,
}

/// Whether a source is directly configured or owned by a team manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceManagement {
    /// Configured directly in the user's store.
    Direct,
    /// Generated from a team repository's `dalo.toml`.
    TeamManifest,
}

impl SourceManagement {
    /// Stable human-readable and serialized label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::TeamManifest => "team_manifest",
        }
    }
}

/// Read-only source origin and pin information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceProvenance {
    /// Configuration authority.
    pub management: SourceManagement,
    /// Team source that owns this declaration, when manifest-managed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_by: Option<String>,
    /// Credential-redacted configured origin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_url: Option<String>,
    /// Branch or manifest version requested by configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_ref: Option<String>,
    /// Canonical resolved commit from `source-lock.toml` or the team checkout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_commit: Option<String>,
    /// Commit currently checked out on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout_commit: Option<String>,
}

/// Per-command cache for checkout HEADs shared by provenance and lock building.
#[derive(Debug, Default)]
pub(crate) struct SourceHeadCache {
    commits: BTreeMap<PathBuf, Result<String, SourceHeadError>>,
}

/// Why a checkout HEAD could not be read.
#[derive(Debug, Clone)]
pub(crate) struct SourceHeadError {
    /// Human-readable failure.
    pub(crate) message: String,
    /// Whether Git itself could not be started, an environmental cause that
    /// no change to the checkout or its pin can fix.
    pub(crate) git_missing: bool,
}

impl From<DaloError> for SourceHeadError {
    fn from(error: DaloError) -> Self {
        Self {
            git_missing: matches!(error, DaloError::GitMissing { .. }),
            message: error.to_string(),
        }
    }
}

impl SourceHeadCache {
    pub(crate) fn resolve(&mut self, source: &SourceConfig) -> Option<String> {
        self.resolve_result(source).ok()
    }

    pub(crate) fn resolve_result(
        &mut self,
        source: &SourceConfig,
    ) -> Result<String, SourceHeadError> {
        self.commits
            .entry(source.path.clone())
            .or_insert_with(|| git::rev_parse_head(&source.path).map_err(SourceHeadError::from))
            .clone()
    }

    /// Resolve the checkout HEADs of several sources concurrently.
    ///
    /// HEADs that are not cached yet land in this cache, so later provenance
    /// and lock passes reuse them. Every read that failed while others ran (a
    /// timeout, a missing descriptor, any Git error) runs again alone before
    /// it is cached. Dirty checks stay out of this on purpose: `git status`
    /// can run user-configured filters, and those may behave differently when
    /// several run at once, so callers check dirty state one source at a time.
    pub(crate) fn prefetch(&mut self, sources: &[&SourceConfig]) {
        let mut pending = BTreeSet::new();
        let paths = sources
            .iter()
            .map(|source| source.path.as_path())
            .filter(|path| !self.commits.contains_key(*path) && pending.insert(*path))
            .collect::<Vec<_>>();
        let heads = git::run_local_reads_bounded(&paths, |path| git::rev_parse_head(path));
        for (path, head) in paths.into_iter().zip(heads) {
            self.commits
                .insert(path.to_path_buf(), head.map_err(SourceHeadError::from));
        }
    }

    /// Whether this cache has resolved (or failed to resolve) `path`.
    #[cfg(test)]
    pub(crate) fn has_resolved(&self, path: &Path) -> bool {
        self.commits.contains_key(path)
    }
}

/// Source priority report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourcePriorityReport {
    /// Updated source.
    pub source: SourceConfig,
    /// Whether the priority differs from its previous value.
    pub changed: bool,
    /// Whether the command ran as dry-run.
    pub dry_run: bool,
}

/// Source namespace report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceNamespaceReport {
    /// Updated source.
    pub source: SourceConfig,
    /// Whether the namespace differs from its previous value.
    pub changed: bool,
    /// Whether the command ran as dry-run.
    pub dry_run: bool,
}

/// All validated data needed to remove one non-local source safely.
#[derive(Debug, Clone)]
pub struct SourceRemovalPlan {
    /// Configuration before removal.
    pub original_config: UserConfig,
    /// Catalog lock before removal.
    pub original_source_lock: SourceLock,
    /// Approval records before removal.
    pub original_approvals: ApprovalsFile,
    /// Configuration after removal.
    pub config: UserConfig,
    /// Catalog lock after removal.
    pub source_lock: SourceLock,
    /// Approval records after removal.
    pub approvals: ApprovalsFile,
    /// User-facing report before materialized links are added.
    pub report: SourceRemoveReport,
}

/// Result of removing a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceRemoveReport {
    /// Removed source ID.
    pub source_id: String,
    /// Checkout path associated with the source.
    pub checkout_path: PathBuf,
    /// Manifest-derived child source IDs removed with a team source.
    pub cascaded_sources: Vec<String>,
    /// Manifest-derived child checkouts removed with a team source.
    pub cascaded_checkout_paths: Vec<PathBuf>,
    /// Whether the checkout was retained at the user's request.
    pub kept_checkout: bool,
    /// Number of source-scoped approval records removed.
    pub removed_approvals: usize,
    /// Whether a catalog lock entry was removed.
    pub removed_catalog_lock: bool,
    /// Owned target links reconciled during removal.
    pub reconciled_links: Vec<SourceRemoveLink>,
    /// Previously active skills deactivated by removing this source.
    pub deactivated_skills: Vec<String>,
    /// Active instruction packs removed with this source.
    pub deactivated_instruction_packs: Vec<crate::instructions::InstructionRemovalOperation>,
    /// Non-fatal checkout cleanup failures after metadata committed.
    pub cleanup_warnings: Vec<String>,
    /// Durable store artifacts that the removal updates or cleans up.
    pub affected_paths: Vec<PathBuf>,
    /// Whether the command ran as dry-run.
    pub dry_run: bool,
}

/// One owned target link reconciled while removing a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceRemoveLink {
    /// Materialization action applied to the link.
    pub kind: MaterializeOperationKind,
    /// Target link path.
    pub path: PathBuf,
}

/// Validate and prepare every durable artifact for source removal.
pub fn plan_remove_source(
    paths: &StorePaths,
    id: &str,
    keep_checkout: bool,
    dry_run: bool,
) -> DaloResult<SourceRemovalPlan> {
    plan_remove_source_with_force(paths, id, keep_checkout, false, dry_run)
}

/// Plan source removal, refusing to delete checkouts with uncommitted/untracked
/// files or unpushed commits unless `keep_checkout` or `force` is set.
pub fn plan_remove_source_with_force(
    paths: &StorePaths,
    id: &str,
    keep_checkout: bool,
    force: bool,
    dry_run: bool,
) -> DaloResult<SourceRemovalPlan> {
    let original_config = store::read_config(paths)?;
    let source = original_config
        .sources
        .iter()
        .find(|source| source.id == id)
        .cloned()
        .ok_or_else(|| {
            DaloError::unknown_source(
                id,
                original_config
                    .sources
                    .iter()
                    .map(|candidate| candidate.id.clone())
                    .collect(),
            )
        })?;
    if let Some(team) = &source.declared_by {
        return Err(DaloError::StateError {
            reason: format!(
                "source `{id}` is managed by `{team}`; edit `{}` in that team repository",
                crate::team_manifest::TEAM_MANIFEST_FILE
            ),
        });
    }
    if source.kind == SourceKind::Local {
        return Err(DaloError::InvalidSourceId {
            id: id.to_owned(),
            reason: "the built-in local source cannot be removed".to_owned(),
        });
    }
    let original_source_lock = catalog::read_source_lock(paths)?;
    let original_approvals = store::read_approvals(paths)?;
    let mut removed_sources = original_config
        .sources
        .iter()
        .filter(|candidate| candidate.id == id || candidate.declared_by.as_deref() == Some(id))
        .cloned()
        .collect::<Vec<_>>();
    removed_sources.sort_by(|left, right| left.id.cmp(&right.id));
    if !keep_checkout && !force {
        for candidate in &removed_sources {
            if let Some(detail) = git::checkout_has_unsaved_work(&candidate.path)? {
                return Err(DaloError::StateError {
                    reason: format!(
                        "source `{}` checkout at `{}` has {detail}; commit/push first, pass `--keep-checkout` to keep the checkout on disk, or pass `--force` to delete it anyway",
                        candidate.id,
                        candidate.path.display()
                    ),
                });
            }
        }
    }
    let removed_source_ids = removed_sources
        .iter()
        .map(|candidate| candidate.id.clone())
        .collect::<BTreeSet<_>>();
    let mut config = original_config.clone();
    config
        .sources
        .retain(|candidate| !removed_source_ids.contains(&candidate.id));
    sort_sources(&mut config.sources);
    let mut source_lock = original_source_lock.clone();
    let before_catalogs = source_lock.catalogs.len();
    source_lock
        .catalogs
        .retain(|entry| !removed_source_ids.contains(&entry.source_id));
    let removed_catalog_lock = source_lock.catalogs.len() != before_catalogs;
    let mut approvals = original_approvals.clone();
    let before_approvals = approvals.approvals.len();
    approvals.approvals.retain(|approval| {
        !removed_source_ids.iter().any(|source_id| {
            approval.value.starts_with(&format!("{source_id}:"))
                || approval.scope == "source" && approval.value == *source_id
        })
    });
    let removed_approvals = before_approvals - approvals.approvals.len();

    let mut affected_paths = vec![
        paths.config_file.clone(),
        paths.source_lock_file.clone(),
        paths.approvals_file.clone(),
        paths.lock_file.clone(),
        paths.state_file.clone(),
    ];
    let cascaded = removed_sources
        .iter()
        .filter(|candidate| candidate.id != id)
        .cloned()
        .collect::<Vec<_>>();
    if !keep_checkout {
        affected_paths.extend(removed_sources.iter().map(|candidate| {
            candidate
                .path
                .parent()
                .map_or_else(|| candidate.path.clone(), Path::to_path_buf)
        }));
    }

    Ok(SourceRemovalPlan {
        original_config,
        original_source_lock,
        original_approvals,
        config,
        source_lock,
        approvals,
        report: SourceRemoveReport {
            source_id: id.to_owned(),
            checkout_path: source.path,
            cascaded_sources: cascaded.iter().map(|source| source.id.clone()).collect(),
            cascaded_checkout_paths: cascaded.iter().map(|source| source.path.clone()).collect(),
            kept_checkout: keep_checkout,
            removed_approvals,
            removed_catalog_lock,
            reconciled_links: Vec::new(),
            deactivated_skills: Vec::new(),
            deactivated_instruction_packs: Vec::new(),
            cleanup_warnings: Vec::new(),
            affected_paths,
            dry_run,
        },
    })
}

/// Sort source configs by precedence and then stable ID.
pub fn sort_sources(sources: &mut [SourceConfig]) {
    sources.sort_by(|left, right| {
        left.priority
            .cmp(&right.priority)
            .then_with(|| left.id.cmp(&right.id))
    });
}

/// Add a team source and clone it into the store.
///
/// When `dry_run` is set, the planned source is computed and returned without
/// cloning, writing config, or recording an approval.
pub fn add_team_source(
    paths: &StorePaths,
    id: &str,
    url: &str,
    namespace: Option<&str>,
    dry_run: bool,
) -> DaloResult<SourceAddReport> {
    add_team_source_scoped(paths, id, url, namespace, None, None, dry_run)
}

/// Add a Git-backed source rooted at an optional checkout subdirectory.
pub fn add_team_source_scoped(
    paths: &StorePaths,
    id: &str,
    url: &str,
    namespace: Option<&str>,
    revision: Option<&str>,
    subpath: Option<&Path>,
    dry_run: bool,
) -> DaloResult<SourceAddReport> {
    add_team_source_with_config_writer(
        paths,
        id,
        url,
        SourceAddOptions {
            namespace,
            revision,
            subpath,
        },
        dry_run,
        store::write_config,
    )
}

#[derive(Clone, Copy, Default)]
struct SourceAddOptions<'a> {
    namespace: Option<&'a str>,
    revision: Option<&'a str>,
    subpath: Option<&'a Path>,
}

/// Resolve a local source location against the caller's working directory.
///
/// Git URL and SCP-style remote syntax is kept verbatim unless it names an
/// existing local path. Everything else that is relative is made absolute
/// before `git clone` changes its working directory to the store checkout
/// parent.
#[must_use]
pub fn resolve_source_location(location: &str, cwd: &Path) -> String {
    let path = Path::new(location);
    if path.is_absolute() {
        return location.to_owned();
    }

    let local_path = normalize_local_path(&cwd.join(path));
    if git::looks_like_remote_location(location) && !local_path.exists() {
        return location.to_owned();
    }

    local_path.to_string_lossy().into_owned()
}

fn normalize_local_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                if normalized.file_name().is_some() {
                    normalized.pop();
                } else if !normalized.has_root() {
                    normalized.push("..");
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

fn add_team_source_with_config_writer<F>(
    paths: &StorePaths,
    id: &str,
    url: &str,
    options: SourceAddOptions<'_>,
    dry_run: bool,
    write_config: F,
) -> DaloResult<SourceAddReport>
where
    F: FnOnce(&StorePaths, &UserConfig) -> DaloResult<()>,
{
    add_team_source_with_config_writer_and_cloner(
        paths,
        id,
        url,
        options,
        dry_run,
        write_config,
        git::clone_repo,
    )
}

fn add_team_source_with_config_writer_and_cloner<F, C>(
    paths: &StorePaths,
    id: &str,
    url: &str,
    options: SourceAddOptions<'_>,
    dry_run: bool,
    write_config: F,
    clone_repo: C,
) -> DaloResult<SourceAddReport>
where
    F: FnOnce(&StorePaths, &UserConfig) -> DaloResult<()>,
    C: FnOnce(&str, &std::path::Path) -> DaloResult<()>,
{
    // Validate the id before anything touches the store: it is joined straight
    // into the checkout path and `git clone`d there, so an id like `../../evil`
    // or `a/b` would escape `sources/` to an attacker-chosen location.
    if !is_valid_source_id(id) {
        return Err(DaloError::InvalidSourceId {
            id: id.to_owned(),
            reason: SOURCE_ID_REQUIREMENTS.to_owned(),
        });
    }
    let namespace = validate_source_namespace(options.namespace)?;
    let subpath = options.subpath.map(validate_source_subpath).transpose()?;
    if let Some(revision) = options.revision {
        git::validate_manifest_revision(revision)?;
    }
    git::validate_remote_url(url)?;

    let mut config = store::read_config(paths)?;
    if let Some(existing) = config
        .sources
        .iter()
        .find(|source| source.id.eq_ignore_ascii_case(id))
    {
        return Err(DaloError::SourceAlreadyExists {
            source_id: existing.id.clone(),
        });
    }

    let checkout = paths.sources_dir.join(id).join("checkout");
    let priority = config
        .sources
        .iter()
        .map(|source| source.priority)
        .max()
        .unwrap_or(0)
        + 10;
    let source = SourceConfig {
        id: id.to_owned(),
        kind: SourceKind::Team,
        path: checkout.clone(),
        subpath: subpath.clone(),
        priority,
        namespace,
        enabled: true,
        trusted: true,
        url: Some(url.to_owned()),
        branch: options.revision.map(str::to_owned),
        update_policy: Some(
            if options.revision.is_some() {
                "pin"
            } else {
                "track"
            }
            .to_owned(),
        ),
        selection: Vec::new(),
        declared_by: None,
        declared_ref: None,
    };

    if dry_run {
        return Ok(SourceAddReport {
            source,
            dry_run: true,
            audits: Vec::new(),
            inventory_warnings: Vec::new(),
            stack_assets: SourceStackAssets::default(),
        });
    }

    clone_source_checkout_with(url, &checkout, clone_repo)?;
    let checkout_result = (|| -> DaloResult<PathBuf> {
        if let Some(revision) = options.revision {
            let commit = git::resolve_manifest_revision(&checkout, revision)?;
            git::checkout_detached(&checkout, &commit)?;
        }
        scoped_source_root(&checkout, subpath.as_deref())
    })();
    let source_root = checkout_result.inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&checkout);
        remove_empty_source_dir(&checkout);
    })?;

    let (audits, inventory_warnings, stack_assets) = audit_source_checkout(paths, id, &source_root)
        .inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&checkout);
            remove_empty_source_dir(&checkout);
        })?;

    // From here on the checkout exists on disk. If persisting the source fails,
    // remove the clone so a later `source add` does not trip over an orphaned
    // checkout that is absent from config.
    finish_team_source(paths, &mut config, source.clone(), write_config).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&checkout);
        remove_empty_source_dir(&checkout);
    })?;

    Ok(SourceAddReport {
        source,
        dry_run: false,
        audits,
        inventory_warnings,
        stack_assets,
    })
}

/// Validate an optional source namespace before it is written to config or used
/// in a materialized target path.
pub fn validate_source_namespace(namespace: Option<&str>) -> DaloResult<Option<String>> {
    let Some(namespace) = namespace else {
        return Ok(None);
    };
    let namespace = namespace.trim();
    if crate::inventory::is_valid_slot_name(namespace) {
        Ok(Some(namespace.to_owned()))
    } else {
        Err(DaloError::InvalidArgument {
            reason: SOURCE_NAMESPACE_REQUIREMENTS.to_owned(),
        })
    }
}

/// Accept only a non-empty relative path made of ordinary components.
pub fn validate_source_subpath(subpath: &Path) -> DaloResult<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in subpath.components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            _ => {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "source subpath `{}` must be relative and contain no `.` or `..` components",
                        subpath.display()
                    ),
                });
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(DaloError::InvalidArgument {
            reason: "source subpath must name a directory inside the checkout".to_owned(),
        });
    }
    Ok(normalized)
}

/// Resolve a source root, refusing missing directories and symlink escapes.
pub fn scoped_source_root(checkout: &Path, subpath: Option<&Path>) -> DaloResult<PathBuf> {
    let Some(subpath) = subpath else {
        return Ok(checkout.to_path_buf());
    };
    let subpath = validate_source_subpath(subpath)?;
    let checkout_canonical = fs::canonicalize(checkout)?;
    let candidate = checkout.join(&subpath);
    let candidate_canonical =
        fs::canonicalize(&candidate).map_err(|error| DaloError::CheckFailed {
            reason: format!(
                "source subpath `{}` is unavailable: {error}",
                subpath.display()
            ),
        })?;
    if !candidate_canonical.starts_with(&checkout_canonical) || !candidate_canonical.is_dir() {
        return Err(DaloError::CheckFailed {
            reason: format!(
                "source subpath `{}` must resolve to a directory inside the checkout",
                subpath.display()
            ),
        });
    }
    Ok(candidate_canonical)
}

/// Count non-skill stack assets under a source root (`instructions/*.md`, `servers/*.toml`,
/// plus already-scanned `agents` and `plugins` counts). Read-only and non-fatal on I/O errors.
pub(crate) fn scan_non_skill_stack_assets(
    source_root: &Path,
    agents: usize,
    plugins: usize,
) -> SourceStackAssets {
    SourceStackAssets {
        instruction_packs: count_files_with_extension(&source_root.join("instructions"), "md"),
        agents,
        plugins,
        mcp_servers: count_files_with_extension(&source_root.join("servers"), "toml"),
    }
}

fn count_files_with_extension(dir: &Path, extension: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            entry.path().extension().and_then(|ext| ext.to_str()) == Some(extension)
                && entry.file_type().is_ok_and(|ty| ty.is_file())
        })
        .count()
}

fn audit_source_checkout(
    paths: &StorePaths,
    source_id: &str,
    source_root: &Path,
) -> DaloResult<(Vec<AuditReport>, Vec<InventoryWarning>, SourceStackAssets)> {
    let inventory = crate::inventory::scan_source(source_id, source_root)?;
    let stack_assets =
        scan_non_skill_stack_assets(source_root, inventory.agents.len(), inventory.plugins.len());
    let audits = inventory
        .skills
        .iter()
        .flat_map(|skill| {
            audit::staged_audit_artifacts(&skill.source_ref, &skill.path, &skill.delivery)
        })
        .map(|(audit_ref, artifact_path)| {
            audit::audit_skill(
                paths,
                &audit_ref,
                &artifact_path,
                &audit::AuditOptions {
                    exclude_root_source_metadata: store::comparable_path(&artifact_path)
                        == store::comparable_path(source_root),
                    ..audit::AuditOptions::default()
                },
            )
        })
        .collect::<DaloResult<Vec<_>>>()?;
    Ok((audits, inventory.warnings, stack_assets))
}

/// Clone a source through a temporary sibling and atomically publish it.
///
/// The caller must hold the store lock. Interrupted-clone directories are safe
/// to remove because no configured source ever points at them.
pub fn clone_source_checkout(url: &str, checkout: &Path) -> DaloResult<()> {
    clone_source_checkout_with(url, checkout, git::clone_repo)
}

/// Clone a new checkout without touching anything already at `checkout`.
///
/// Unlike [`clone_source_checkout`], an existing entry at `checkout` is never
/// treated as interrupted-clone debris: the clone is refused instead. The
/// clone is staged in a temporary directory this call owns and then renamed
/// into place, so a failure removes only that temporary directory.
pub(crate) fn clone_new_source_checkout(url: &str, checkout: &Path) -> DaloResult<()> {
    if std::fs::symlink_metadata(checkout).is_ok() {
        return Err(DaloError::SourceCheckoutExists {
            path: checkout.to_path_buf(),
            reason: "sync neither clones over nor removes it; move it aside, then run `dalo sync`"
                .to_owned(),
        });
    }
    let Some(parent) = checkout.parent() else {
        return Err(DaloError::InvalidStorePath {
            path: checkout.to_path_buf(),
            reason: "source checkout has no parent directory".to_owned(),
        });
    };
    std::fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".catalog-clone-")
        .tempdir_in(parent)?;
    let staged = staging.path().join("checkout");
    git::clone_repo(url, &staged)?;
    // `rename` refuses a non-empty directory that appeared meanwhile.
    std::fs::rename(&staged, checkout)?;
    Ok(())
}

/// Acquire only a manifest catalog's selected directory and exact commit.
/// The ordinary clone staging rules still protect an existing checkout.
pub(crate) fn clone_scoped_catalog_checkout(
    url: &str,
    checkout: &Path,
    commit: &str,
    scope: &str,
) -> DaloResult<()> {
    clone_source_checkout_with(url, checkout, |url, temporary| {
        git::acquire_pinned_project_commit(url, temporary, commit, Some(scope))?;
        git::mark_scoped_catalog_checkout(temporary, scope)
    })
}

fn clone_source_checkout_with<C>(url: &str, checkout: &Path, clone_repo: C) -> DaloResult<()>
where
    C: FnOnce(&str, &Path) -> DaloResult<()>,
{
    // Legacy interrupted clones were written directly to `checkout`. Only
    // remove an obviously incomplete directory. A Git checkout can contain
    // user work, so it always requires an explicit recovery decision.
    if checkout.exists() {
        if checkout.join(".git").exists() {
            return Err(DaloError::SourceCheckoutExists {
                path: checkout.to_path_buf(),
                reason: "restore its source config or move/remove the checkout before retrying"
                    .to_owned(),
            });
        }
        std::fs::remove_dir_all(checkout)?;
    }

    let Some(parent) = checkout.parent() else {
        return Err(DaloError::InvalidStorePath {
            path: checkout.to_path_buf(),
            reason: "source checkout has no parent directory".to_owned(),
        });
    };
    std::fs::create_dir_all(parent)?;
    remove_interrupted_clone_dirs(parent)?;

    let temporary_checkout =
        checkout.with_file_name(format!(".checkout-tmp-{}", std::process::id()));
    clone_repo(url, &temporary_checkout).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&temporary_checkout);
        remove_empty_source_dir(checkout);
    })?;
    std::fs::rename(&temporary_checkout, checkout).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&temporary_checkout);
        remove_empty_source_dir(checkout);
    })?;
    Ok(())
}

fn remove_interrupted_clone_dirs(parent: &Path) -> DaloResult<()> {
    for entry in std::fs::read_dir(parent)? {
        let entry = entry?;
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(".checkout-tmp-")
        {
            continue;
        }
        let metadata = std::fs::symlink_metadata(entry.path())?;
        if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn remove_empty_source_dir(checkout: &Path) {
    if let Some(parent) = checkout.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

/// Return whether a source ID is safe to use as a store path component.
///
/// A source ID becomes a single directory below `sources/` and feeds approval
/// records and resolver output, so it is limited to a conservative path token:
/// non-empty, never the `.`/`..` traversal segments, and limited to
/// `[A-Za-z0-9._-]` (no `/` path separators). Skill slot names are stricter
/// because they are materialized into user-facing target directories.
#[must_use]
pub fn is_valid_source_id(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_SOURCE_ID_LENGTH || value == "." || value == ".." {
        return false;
    }

    value.chars().all(|character| {
        character.is_ascii_alphanumeric()
            || character == '-'
            || character == '_'
            || character == '.'
    })
}

/// Persist a freshly cloned team source into config.
///
/// User-added sources are `trusted: true`, and the resolver treats trusted
/// sources as approved, so no approval record is needed. If the config write
/// fails, the caller removes the clone so `config.toml` never references a
/// checkout that does not exist.
fn finish_team_source(
    paths: &StorePaths,
    config: &mut UserConfig,
    source: SourceConfig,
    write_config: impl FnOnce(&StorePaths, &UserConfig) -> DaloResult<()>,
) -> DaloResult<()> {
    config.sources.push(source);
    sort_sources(&mut config.sources);
    write_config(paths, config)?;
    Ok(())
}

/// List configured sources.
#[must_use = "the source list report should be rendered or inspected"]
pub fn list_sources(paths: &StorePaths) -> DaloResult<SourceListReport> {
    let mut sources = store::read_config(paths)?.sources;
    sort_sources(&mut sources);
    let source_lock = catalog::read_source_lock(paths).ok();
    let sources = sources
        .into_iter()
        .map(|source| SourceListEntry {
            provenance: source_provenance(&source, source_lock.as_ref()),
            source,
        })
        .collect();
    Ok(SourceListReport { sources })
}

/// Assemble stable provenance without mutating or fetching a source.
#[must_use]
pub fn source_provenance(
    source: &SourceConfig,
    source_lock: Option<&SourceLock>,
) -> SourceProvenance {
    source_provenance_with_head_cache(source, source_lock, &mut SourceHeadCache::default())
}

pub(crate) fn source_provenance_with_head_cache(
    source: &SourceConfig,
    source_lock: Option<&SourceLock>,
    head_cache: &mut SourceHeadCache,
) -> SourceProvenance {
    let checkout_commit = (source.kind != SourceKind::Local)
        .then(|| head_cache.resolve(source))
        .flatten();
    let resolved_commit = match source.kind {
        SourceKind::Catalog => source_lock
            .and_then(|lock| lock.catalog(&source.id))
            .map(|lock| lock.commit.clone()),
        SourceKind::Team => checkout_commit.clone(),
        SourceKind::Local => None,
    };
    SourceProvenance {
        management: if source.declared_by.is_some() {
            SourceManagement::TeamManifest
        } else {
            SourceManagement::Direct
        },
        declared_by: source.declared_by.clone(),
        origin_url: source.url.as_deref().map(git::display_remote_url),
        requested_ref: source
            .declared_ref
            .clone()
            .or_else(|| source.branch.clone()),
        resolved_commit,
        checkout_commit,
    }
}

/// Update source priority.
///
/// When `dry_run` is set, the updated source is returned without writing config.
pub fn set_source_priority(
    paths: &StorePaths,
    id: &str,
    priority: i32,
    dry_run: bool,
) -> DaloResult<SourcePriorityReport> {
    let mut config = store::read_config(paths)?;
    let Some(source) = config.sources.iter_mut().find(|source| source.id == id) else {
        return Err(DaloError::unknown_source(
            id,
            config
                .sources
                .iter()
                .map(|candidate| candidate.id.clone())
                .collect(),
        ));
    };
    if let Some(team) = &source.declared_by {
        return Err(DaloError::StateError {
            reason: format!(
                "source `{id}` is managed by `{team}`; edit `{}` in that team repository",
                crate::team_manifest::TEAM_MANIFEST_FILE
            ),
        });
    }
    // The local source is the guaranteed override (priority 0); refuse to move it,
    // otherwise a team skill could shadow a locally adapted one.
    if source.kind == SourceKind::Local {
        return Err(DaloError::LocalSourcePriorityFixed {
            source_id: id.to_owned(),
        });
    }
    let changed = source.priority != priority;
    source.priority = priority;
    let source = source.clone();

    if changed && !dry_run {
        sort_sources(&mut config.sources);
        store::write_config(paths, &config)?;
    }

    Ok(SourcePriorityReport {
        source,
        changed,
        dry_run,
    })
}

/// Set or clear the optional namespace applied to all skills from one source.
pub fn set_source_namespace(
    paths: &StorePaths,
    id: &str,
    namespace: Option<&str>,
    dry_run: bool,
) -> DaloResult<SourceNamespaceReport> {
    let namespace = validate_source_namespace(namespace)?;
    let mut config = store::read_config(paths)?;
    let Some(source) = config.sources.iter_mut().find(|source| source.id == id) else {
        return Err(DaloError::unknown_source(
            id,
            config
                .sources
                .iter()
                .map(|candidate| candidate.id.clone())
                .collect(),
        ));
    };
    if let Some(team) = &source.declared_by {
        return Err(DaloError::StateError {
            reason: format!(
                "source `{id}` is managed by `{team}`; edit `{}` in that team repository",
                crate::team_manifest::TEAM_MANIFEST_FILE
            ),
        });
    }
    // The local source is the guaranteed override. Namespacing it would rename
    // every local skill and prevent those adaptations from occupying their
    // original slots.
    if source.kind == SourceKind::Local && namespace.is_some() {
        return Err(DaloError::StateError {
            reason: format!(
                "source `{id}` is the local source; its namespace is fixed and cannot be changed"
            ),
        });
    }
    let changed = source.namespace != namespace;
    source.namespace = namespace;
    let source = source.clone();
    if changed && !dry_run {
        store::write_config(paths, &config)?;
    }
    Ok(SourceNamespaceReport {
        source,
        changed,
        dry_run,
    })
}

/// Refresh clean tracking team sources before sync.
///
/// Missing or unknown update policies are treated as pinned and are not pulled.
pub fn refresh_tracking_team_sources(
    paths: &StorePaths,
) -> DaloResult<Vec<TrackingSourceRefreshFailure>> {
    let config = store::read_config(paths)?;
    refresh_tracking_team_sources_from_config(paths, &config)
}

/// Refresh clean tracking team sources from an already-read config.
///
/// Missing or unknown update policies are treated as pinned and are not pulled.
pub fn refresh_tracking_team_sources_from_config(
    paths: &StorePaths,
    config: &UserConfig,
) -> DaloResult<Vec<TrackingSourceRefreshFailure>> {
    let (fetch_paths, candidates) = prepare_tracking_refreshes(config, git::is_dirty)?;
    let fetch_errors = git::fetch_upstreams_bounded(&fetch_paths)
        .into_iter()
        .map(|result| result.err().map(|error| RefreshError::from(&error)))
        .collect::<Vec<_>>();
    let mut failures = Vec::new();
    for candidate in candidates {
        let (source, fetch_index) = match candidate {
            PreparedTrackingSource::InspectionFailure { source, reason } => {
                failures.push(TrackingSourceRefreshFailure {
                    id: source.id.clone(),
                    path: source.path.clone(),
                    reason: format!("could not inspect tracking checkout: {}", reason.message),
                    git_missing: reason.git_missing,
                });
                continue;
            }
            PreparedTrackingSource::Fetch {
                source,
                fetch_index,
            } => (source, fetch_index),
        };
        if let Some(error) = &fetch_errors[fetch_index] {
            failures.push(TrackingSourceRefreshFailure {
                id: source.id.clone(),
                path: source.path.clone(),
                reason: format!("could not refresh tracking source: {}", error.message),
                git_missing: error.git_missing,
            });
            continue;
        }
        if let Err(error) = audit_and_fast_forward_fetched_source(paths, source) {
            if matches!(error, DaloError::AuditBlocked { .. }) {
                return Err(error);
            }
            failures.push(TrackingSourceRefreshFailure {
                id: source.id.clone(),
                path: source.path.clone(),
                reason: format!("could not refresh tracking source: {error}"),
                git_missing: matches!(error, DaloError::GitMissing { .. }),
            });
        }
    }
    Ok(failures)
}

/// A refresh step's failure and whether it is only a missing Git.
#[derive(Debug, Clone)]
struct RefreshError {
    message: String,
    git_missing: bool,
}

impl From<&DaloError> for RefreshError {
    fn from(error: &DaloError) -> Self {
        Self {
            message: error.to_string(),
            git_missing: matches!(error, DaloError::GitMissing { .. }),
        }
    }
}

enum PreparedTrackingSource<'a> {
    InspectionFailure {
        source: &'a SourceConfig,
        reason: RefreshError,
    },
    Fetch {
        source: &'a SourceConfig,
        fetch_index: usize,
    },
}

fn prepare_tracking_refreshes<'a, D>(
    config: &'a UserConfig,
    mut inspect_dirty: D,
) -> DaloResult<(Vec<PathBuf>, Vec<PreparedTrackingSource<'a>>)>
where
    D: FnMut(&Path) -> DaloResult<bool>,
{
    let tracking_sources = config
        .sources
        .iter()
        .filter(|source| {
            source.enabled
                && source.kind == SourceKind::Team
                && source.update_policy.as_deref() == Some("track")
        })
        .collect::<Vec<_>>();

    // Establish every local safety precondition before any worker starts a
    // network operation. Checkouts that resolve to the same physical path
    // share one inspection and one fetch so Git never mutates one repository
    // concurrently through duplicate configuration entries.
    let mut inspections = BTreeMap::new();
    let mut fetch_paths = Vec::new();
    let mut fetch_index_by_path = BTreeMap::new();
    let mut prepared = Vec::new();
    for source in tracking_sources {
        let comparable_path = store::comparable_path(&source.path);
        let inspection = inspections
            .entry(comparable_path.clone())
            .or_insert_with(|| {
                inspect_dirty(&source.path).map_err(|error| RefreshError::from(&error))
            });
        match inspection {
            Ok(true) => {
                return Err(DaloError::DirtySource {
                    source_id: source.id.clone(),
                    path: source.path.clone(),
                });
            }
            Ok(false) => {}
            Err(reason) => {
                prepared.push(PreparedTrackingSource::InspectionFailure {
                    source,
                    reason: reason.clone(),
                });
                continue;
            }
        }
        let fetch_index = *fetch_index_by_path
            .entry(comparable_path)
            .or_insert_with(|| {
                let index = fetch_paths.len();
                fetch_paths.push(source.path.clone());
                index
            });
        prepared.push(PreparedTrackingSource::Fetch {
            source,
            fetch_index,
        });
    }
    Ok((fetch_paths, prepared))
}

fn audit_and_fast_forward_fetched_source(
    paths: &StorePaths,
    source: &SourceConfig,
) -> DaloResult<()> {
    let upstream = git::rev_parse(&source.path, "@{upstream}")?;
    let incoming = git::revision_count(&source.path, "HEAD", &upstream)?;
    let staging_root = paths.sources_dir.join(".audit-staging");
    if incoming == 0 {
        // Nothing is pending, so any retained staging checkout for this source
        // is obsolete (an update that was installed or withdrawn) and must not
        // linger where `dalo audit` could bind an acceptance to it.
        if staging_root.is_dir() {
            cleanup_obsolete_staging_worktrees(source, &staging_root, &staging_root)?;
            let _ = fs::remove_dir(&staging_root);
        }
        return Ok(());
    }
    if git::revision_count(&source.path, &upstream, "HEAD")? != 0 {
        return Err(DaloError::TrackingSourceNotFastForward {
            source_id: source.id.clone(),
            path: source.path.clone(),
        });
    }

    fs::create_dir_all(&staging_root)?;
    let staging_path = staging_root.join(format!("{}-{upstream}", source.id));
    cleanup_obsolete_staging_worktrees(source, &staging_root, &staging_path)?;
    recreate_staging_worktree(&source.path, &staging_path, &upstream)?;

    let audit_result = (|| -> DaloResult<()> {
        let source_root = scoped_source_root(&staging_path, source.subpath.as_deref())?;
        let inventory = crate::inventory::scan_source(&source.id, &source_root)?;
        let mut blocked = Vec::new();
        let mut audited = Vec::new();
        for skill in inventory.skills {
            // Audit what the live gate will link after the fast-forward,
            // including prebuilt provider artifacts outside the logical
            // skill directory.
            for (audit_ref, artifact_path) in
                audit::staged_audit_artifacts(&skill.source_ref, &skill.path, &skill.delivery)
            {
                let report = audit::audit_skill(
                    paths,
                    &audit_ref,
                    &artifact_path,
                    &audit::AuditOptions {
                        exclude_root_source_metadata: store::comparable_path(&artifact_path)
                            == store::comparable_path(&source_root),
                        ..audit::AuditOptions::default()
                    },
                )?;
                audited.push((store::comparable_path(&artifact_path), audit_ref.clone()));
                if report.is_blocking() {
                    blocked.push((audit_ref, artifact_path, audit_finding_summary(&report)));
                }
            }
        }
        let unsafe_links = linked_paths_blocked_in_candidate(
            paths,
            &source.id,
            &source.path,
            &staging_path,
            &audited,
            &mut |audit_ref, path| {
                audit::audit_skill(
                    paths,
                    audit_ref,
                    path,
                    &audit::AuditOptions {
                        persist: false,
                        ..audit::AuditOptions::default()
                    },
                )
            },
        )?;
        if blocked.is_empty() && unsafe_links.is_empty() {
            Ok(())
        } else {
            let mut reasons = blocked
                .iter()
                .map(|(source_ref, path, finding_summary)| {
                    // Provider-qualified decisions are reviewed by ref, because
                    // providers may share one directory but never one acceptance.
                    let inspect = if source_ref.contains('@') {
                        crate::error::shell_quote_argument(source_ref)
                    } else {
                        crate::error::shell_quote_path(path)
                    };
                    format!(
                        "{source_ref} ({finding_summary}); inspect with `dalo audit {inspect}`; then, only if the risk is accepted, add `--accept-risk ''` with your reason between the quotes"
                    )
                })
                .collect::<Vec<_>>();
            reasons.extend(unsafe_links);
            Err(DaloError::AuditBlocked {
                reason: format!(
                    "staged security audit blocked upstream commit {upstream} ({})",
                    reasons.join(", ")
                ),
            })
        }
    })();
    if let Err(error) = audit_result {
        if matches!(error, DaloError::AuditBlocked { .. }) {
            // Keep the staged worktree so the user can inspect and explicitly
            // accept this exact hash. The next sync recreates it from the
            // commit before auditing again.
            return Err(error);
        }
        if let Err(cleanup) = git::remove_worktree(&source.path, &staging_path) {
            return Err(DaloError::Io(std::io::Error::other(format!(
                "{error}; additionally failed to remove staged audit worktree: {cleanup}"
            ))));
        }
        return Err(error);
    }
    git::remove_worktree(&source.path, &staging_path)?;
    let _ = fs::remove_dir(&staging_root);
    git::fast_forward_to(&source.path, &upstream)
}

/// Replace any retained staging checkout with a fresh one at `commit`.
///
/// The staged audit reads working-tree files, but the live checkout later
/// fast-forwards to the commit's Git objects. Git status cannot prove a
/// retained worktree still matches its commit (index flags such as
/// `skip-worktree` hide local edits), so every audit starts from a fresh
/// checkout and the audited bytes are the bytes that will be published.
pub(crate) fn recreate_staging_worktree(
    repo: &Path,
    staging_path: &Path,
    commit: &str,
) -> DaloResult<()> {
    if staging_path.exists() || fs::symlink_metadata(staging_path).is_ok() {
        let _ = git::remove_worktree(repo, staging_path);
        if fs::symlink_metadata(staging_path).is_ok() {
            fs::remove_dir_all(staging_path)?;
        }
    }
    git::prune_worktrees(repo)?;
    git::add_detached_worktree(repo, staging_path, commit)
}

/// Check every currently owned link into `live_root` against the candidate.
///
/// Inventory only reports skills it can still deliver, but sync preserves an
/// owned link whose delivery became invalid. After the advance that link
/// exposes the candidate's bytes at the same checkout-relative path, so each
/// one must be covered by a candidate audit under every decision the link was
/// created under, be absent, or pass `audit_link` here under each uncovered
/// decision. `audited` lists the comparable path and audit reference of every
/// candidate artifact audit. A link that resolves into the checkout but cannot
/// be mapped to a checkout-relative path blocks the advance. Returns one human
/// reason per link that blocks it.
pub(crate) fn linked_paths_blocked_in_candidate(
    paths: &StorePaths,
    source_id: &str,
    live_root: &Path,
    candidate_root: &Path,
    audited: &[(PathBuf, String)],
    audit_link: &mut dyn FnMut(&str, &Path) -> DaloResult<AuditReport>,
) -> DaloResult<Vec<String>> {
    let state = store::read_state(paths)?;
    let comparable_live_root = store::comparable_path(live_root);
    let mut reasons = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for owned in &state.owned_skills {
        let relative = match linked_relative_path(owned, &comparable_live_root) {
            LinkedPath::Unrelated => continue,
            LinkedPath::Unmappable(destination) => {
                reasons.push(format!(
                    "linked `{}` resolves into this checkout through `{}`, which cannot be checked against the candidate; relink it with `dalo sync` from an unchanged checkout or remove the link before advancing",
                    crate::term::terminal_safe_text(&owned.slot_name),
                    crate::term::terminal_safe_text(&destination.display().to_string())
                ));
                continue;
            }
            LinkedPath::Relative(relative) => relative,
        };
        let decisions = owned_link_decisions(source_id, &state, owned);
        if !seen.insert((relative.clone(), decisions.clone())) {
            continue;
        }
        let candidate = candidate_root.join(&relative);
        let comparable_candidate = store::comparable_path(&candidate);
        let uncovered = decisions
            .iter()
            .filter(|decision| !decision.is_covered(audited, &comparable_candidate))
            .collect::<Vec<_>>();
        if uncovered.is_empty() {
            // The candidate audit already decided exactly these bytes under
            // every decision this link was created under.
            continue;
        }
        // Walk the candidate path one component at a time so a symlink that
        // redirects the linked directory is refused rather than followed.
        let mut walked = candidate_root.to_path_buf();
        let mut redirected = false;
        let mut missing = false;
        for component in relative.components() {
            walked.push(component);
            match fs::symlink_metadata(&walked) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    redirected = true;
                    break;
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    missing = true;
                    break;
                }
                Err(error) => return Err(error.into()),
            }
        }
        let first_uncovered = uncovered[0].audit_ref();
        if redirected {
            reasons.push(format!(
                "linked `{}` would resolve through a symbolic link at `{}` that the candidate audit does not cover for `{}`; fix the upstream delivery before advancing",
                crate::term::terminal_safe_text(&owned.slot_name),
                crate::term::terminal_safe_text(&relative.display().to_string()),
                crate::term::terminal_safe_text(&first_uncovered)
            ));
            continue;
        }
        if missing || !candidate.is_dir() {
            continue;
        }
        // Audit under this link's own decisions, so an acceptance recorded for
        // another skill or provider never covers these bytes.
        for decision in uncovered {
            let audit_ref = decision.audit_ref();
            let report = audit_link(&audit_ref, &candidate)?;
            if report.is_blocking() {
                reasons.push(format!(
                    "linked `{}` at `{}` is no longer a valid delivery for `{}` in this commit and its content is blocked ({}); fix the upstream delivery before advancing",
                    crate::term::terminal_safe_text(&owned.slot_name),
                    crate::term::terminal_safe_text(&relative.display().to_string()),
                    crate::term::terminal_safe_text(&audit_ref),
                    audit_finding_summary(&report)
                ));
                break;
            }
        }
    }
    Ok(reasons)
}

enum LinkedPath {
    /// The link does not resolve into this checkout.
    Unrelated,
    /// Checkout-relative path, with every component inside the checkout kept
    /// lexically so intermediate symlinks stay visible.
    Relative(PathBuf),
    /// The link resolves into this checkout but its lexical path does not
    /// pass through the checkout root.
    Unmappable(PathBuf),
}

/// Map an owned link's actual destination onto the checkout.
///
/// The link's own destination wins over the recorded store path, because
/// state may hold a canonicalized path that hides an intermediate symlink the
/// link still passes through. Ancestors are matched against the checkout root
/// from the filesystem root down, so a symlinked store or `sources` directory
/// above the checkout never collapses components inside it.
fn linked_relative_path(owned: &store::OwnedSkillState, comparable_live_root: &Path) -> LinkedPath {
    let destination = fs::read_link(&owned.link_path).map_or_else(
        |_| owned.store_path.clone(),
        |target| {
            if target.is_absolute() {
                target
            } else {
                owned
                    .link_path
                    .parent()
                    .map_or_else(|| target.clone(), |parent| parent.join(&target))
            }
        },
    );
    let destination = lexically_normalized(&destination);
    let ancestors = destination.ancestors().collect::<Vec<_>>();
    for ancestor in ancestors.iter().rev() {
        if store::comparable_path(ancestor) == comparable_live_root {
            return destination.strip_prefix(ancestor).map_or_else(
                |_| LinkedPath::Unmappable(destination.clone()),
                |relative| LinkedPath::Relative(relative.to_path_buf()),
            );
        }
    }
    let resolves_inside = [&destination, &owned.store_path]
        .into_iter()
        .any(|recorded| store::comparable_path(recorded).starts_with(comparable_live_root));
    if resolves_inside {
        LinkedPath::Unmappable(destination)
    } else {
        LinkedPath::Unrelated
    }
}

fn lexically_normalized(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    normalized
}

/// One audit decision an owned link was created under.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum LinkDecision {
    /// A direct skill, decided under its unqualified reference.
    Direct(String),
    /// A recorded provider artifact, decided under `<ref>@<provider>`.
    Provider(String, String),
    /// A prebuilt link whose provider was not recorded (one physical
    /// directory shared by several logical targets): the target's own
    /// provider decision, or the universal fallback when the skill maps no
    /// artifact for that target.
    Target(String, String),
}

impl LinkDecision {
    fn audit_ref(&self) -> String {
        match self {
            Self::Direct(base) => base.clone(),
            Self::Provider(base, provider) | Self::Target(base, provider) => {
                format!("{base}@{provider}")
            }
        }
    }

    fn is_covered(&self, audited: &[(PathBuf, String)], path: &Path) -> bool {
        let at_path = |reference: &str| {
            audited
                .iter()
                .any(|(audited_path, audited_ref)| audited_path == path && audited_ref == reference)
        };
        match self {
            Self::Direct(_) | Self::Provider(..) => at_path(&self.audit_ref()),
            Self::Target(base, _) => {
                let own = self.audit_ref();
                at_path(&own)
                    || (!audited.iter().any(|(_, reference)| reference == &own)
                        && at_path(&format!("{base}@universal")))
            }
        }
    }
}

/// The decisions an owned link was created under, from its recorded skill
/// reference, delivery mode and provider. A prebuilt link without a recorded
/// provider needs every logical target of its materialization directory.
fn owned_link_decisions(
    source_id: &str,
    state: &store::StateFile,
    owned: &store::OwnedSkillState,
) -> Vec<LinkDecision> {
    let recorded = |key: &str| owned.extra.get(key).and_then(toml::Value::as_str);
    let base = recorded("source_ref")
        .map_or_else(|| format!("{source_id}:{}", owned.slot_name), str::to_owned);
    if let Some(provider) = recorded("delivery_provider") {
        return vec![LinkDecision::Provider(base, provider.to_owned())];
    }
    match recorded("delivery_mode") {
        None | Some("direct") => vec![LinkDecision::Direct(base)],
        Some(_) => {
            let link_dir = owned.link_path.parent().map(store::comparable_path);
            let mut targets = state
                .materialization_dirs
                .iter()
                .find(|dir| link_dir.as_ref() == Some(&store::comparable_path(&dir.path)))
                .map(|dir| dir.logical_targets.clone())
                .unwrap_or_default();
            if !targets.contains(&owned.target_id) {
                targets.push(owned.target_id.clone());
            }
            targets.sort();
            targets.dedup();
            targets
                .into_iter()
                .map(|target| LinkDecision::Target(base.clone(), target))
                .collect()
        }
    }
}

fn audit_finding_summary(report: &AuditReport) -> String {
    let finding_count = report.static_findings.len()
        + report
            .agent_review
            .as_ref()
            .map_or(0, |review| review.findings.len());
    let finding_word = if finding_count == 1 {
        "finding"
    } else {
        "findings"
    };
    let max_severity = report
        .max_severity
        .expect("a blocking audit report has a maximum severity");
    format!(
        "{finding_count} {finding_word}, max {}",
        max_severity.as_str()
    )
}

fn cleanup_obsolete_staging_worktrees(
    source: &SourceConfig,
    staging_root: &Path,
    keep: &Path,
) -> DaloResult<()> {
    for entry in fs::read_dir(staging_root)? {
        let entry = entry?;
        let path = entry.path();
        if path == keep || !staging_entry_belongs_to_source(&entry.file_name(), &source.id) {
            continue;
        }
        if git::remove_worktree(&source.path, &path).is_err() {
            fs::remove_dir_all(&path)?;
        }
    }
    git::prune_worktrees(&source.path)
}

pub(crate) fn staging_entry_belongs_to_source(name: &std::ffi::OsStr, source_id: &str) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let Some(commit) = name
        .strip_prefix(source_id)
        .and_then(|suffix| suffix.strip_prefix('-'))
    else {
        return false;
    };
    matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
fn refresh_tracking_team_sources_with<D, P>(
    config: &UserConfig,
    mut is_dirty: D,
    mut pull_ff_only: P,
) -> DaloResult<Vec<TrackingSourceRefreshFailure>>
where
    D: FnMut(&Path) -> DaloResult<bool>,
    P: FnMut(&Path) -> DaloResult<()>,
{
    let mut failures = Vec::new();
    for source in config.sources.iter().filter(|source| {
        source.enabled
            && source.kind == SourceKind::Team
            && source.update_policy.as_deref() == Some("track")
    }) {
        match is_dirty(&source.path) {
            Ok(true) => {
                return Err(DaloError::DirtySource {
                    source_id: source.id.clone(),
                    path: source.path.clone(),
                });
            }
            Ok(false) => {}
            Err(error) => {
                failures.push(TrackingSourceRefreshFailure {
                    id: source.id.clone(),
                    path: source.path.clone(),
                    reason: format!("could not inspect tracking checkout: {error}"),
                    git_missing: matches!(error, DaloError::GitMissing { .. }),
                });
                continue;
            }
        }
        if let Err(error) = pull_ff_only(&source.path) {
            failures.push(TrackingSourceRefreshFailure {
                id: source.id.clone(),
                path: source.path.clone(),
                reason: format!("could not refresh tracking source: {error}"),
                git_missing: matches!(error, DaloError::GitMissing { .. }),
            });
        }
    }

    Ok(failures)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::*;
    use proptest::prelude::*;

    #[test]
    fn scoped_source_root_should_reject_symlinks_outside_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let checkout = temp.path().join("checkout");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&checkout).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, checkout.join("skills")).unwrap();

        assert!(scoped_source_root(&checkout, Some(Path::new("skills"))).is_err());
    }

    #[test]
    fn is_valid_source_id_should_reject_traversal_and_slash_ids() {
        assert!(!is_valid_source_id(".."));
        assert!(!is_valid_source_id("a/b"));
        assert!(!is_valid_source_id(""));
        assert!(!is_valid_source_id(&"a".repeat(MAX_SOURCE_ID_LENGTH + 1)));
    }

    #[test]
    fn is_valid_source_id_should_accept_plain_id() {
        assert!(is_valid_source_id("company"));
    }

    #[test]
    fn staging_entry_match_should_disambiguate_dash_prefixed_source_ids() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let sha256_commit = format!("{commit}0123456789abcdef01234567");
        assert!(staging_entry_belongs_to_source(
            std::ffi::OsStr::new(&format!("team-{commit}")),
            "team"
        ));
        assert!(!staging_entry_belongs_to_source(
            std::ffi::OsStr::new(&format!("team-eu-{commit}")),
            "team"
        ));
        assert!(staging_entry_belongs_to_source(
            std::ffi::OsStr::new(&format!("team-eu-{commit}")),
            "team-eu"
        ));
        assert!(staging_entry_belongs_to_source(
            std::ffi::OsStr::new(&format!("team-{sha256_commit}")),
            "team"
        ));
        assert!(!staging_entry_belongs_to_source(
            std::ffi::OsStr::new("team-not-a-commit"),
            "team"
        ));
    }

    proptest! {
        #[test]
        fn valid_source_ids_should_stay_single_path_components(value in "\\PC{0,64}") {
            if is_valid_source_id(&value) {
                prop_assert!(!value.is_empty());
                prop_assert_ne!(value.as_str(), ".");
                prop_assert_ne!(value.as_str(), "..");
                prop_assert!(!value.contains('/'));
                let portable = value.chars().all(|character| {
                    character.is_ascii_alphanumeric()
                        || character == '-'
                        || character == '_'
                        || character == '.'
                });
                prop_assert!(portable);
            }
        }
    }

    #[test]
    fn add_team_source_should_reject_traversal_id_without_cloning() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);

        let error = add_team_source(
            &paths,
            "../../evil",
            "https://example.invalid/repo.git",
            None,
            false,
        )
        .expect_err("traversal id should be rejected");

        assert!(matches!(error, DaloError::InvalidSourceId { .. }));
        // The id must be rejected before any clone target is touched, so nothing
        // may have been written below (or alongside) the sources directory.
        assert!(
            !paths
                .sources_dir
                .join("../../evil")
                .join("checkout")
                .exists()
        );
        assert!(
            std::fs::read_dir(&paths.sources_dir)
                .expect("sources dir should exist")
                .next()
                .is_none()
        );
    }

    #[test]
    fn add_team_source_should_reject_url_userinfo_before_cloning_or_persisting() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);

        let error = add_team_source(
            &paths,
            "company",
            "https://octo:token-value@example.invalid/repo.git",
            None,
            false,
        )
        .expect_err("credential-bearing URL should be rejected");

        assert!(matches!(error, DaloError::UnsafeRemoteUrl));
        assert!(!paths.sources_dir.join("company").exists());
        let config = store::read_config(&paths).expect("config should remain readable");
        assert!(!config.sources.iter().any(|source| source.id == "company"));
    }

    #[test]
    fn add_team_source_should_remove_checkout_when_persisting_fails() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let repo = temp_dir.path().join("team-repo");
        create_git_repo(&repo);
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let checkout = paths.sources_dir.join("company").join("checkout");

        let error = add_team_source_with_config_writer(
            &paths,
            "company",
            &repo.to_string_lossy(),
            SourceAddOptions::default(),
            false,
            |_, _| Err(DaloError::Io(std::io::Error::other("persist failed"))),
        )
        .expect_err("add should fail when config cannot be recorded");

        assert!(matches!(error, DaloError::Io(_)));
        // The orphaned checkout must be gone so a later `source add` is not blocked
        // by a stale checkout, and config must not reference the half-added source.
        assert!(!checkout.exists());
        let config = store::read_config(&paths).expect("config should remain readable");
        assert!(!config.sources.iter().any(|source| source.id == "company"));
    }

    #[test]
    fn add_team_source_should_remove_checkout_when_clone_fails() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let checkout = paths.sources_dir.join("company").join("checkout");

        let error = add_team_source_with_config_writer_and_cloner(
            &paths,
            "company",
            "https://example.invalid/repo.git",
            SourceAddOptions::default(),
            false,
            store::write_config,
            |_, checkout| {
                std::fs::create_dir_all(checkout.join(".git"))?;
                std::fs::write(checkout.join("PARTIAL"), "left by clone")?;
                Err(DaloError::CommandFailed {
                    program: "git".to_owned(),
                    args: "clone".to_owned(),
                    cwd: checkout
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."))
                        .into(),
                    status: "timed out after 1s".to_owned(),
                    stderr: "git command timed out".to_owned(),
                    git_said_at: None,
                })
            },
        )
        .expect_err("clone failure should fail source add");

        assert!(matches!(error, DaloError::CommandFailed { .. }));
        assert!(!checkout.exists());
        let config = store::read_config(&paths).expect("config should remain readable");
        assert!(!config.sources.iter().any(|source| source.id == "company"));
    }

    #[test]
    fn add_team_source_should_replace_an_orphaned_legacy_checkout() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let repo = temp_dir.path().join("team-repo");
        create_git_repo(&repo);
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let checkout = paths.sources_dir.join("company").join("checkout");
        std::fs::create_dir_all(&checkout).expect("legacy checkout should be created");
        std::fs::write(checkout.join("PARTIAL"), "interrupted clone")
            .expect("legacy marker should be written");

        let report = add_team_source(&paths, "company", &repo.to_string_lossy(), None, false)
            .expect("orphaned checkout should not block a retry");

        assert!(report.source.path.join(".git").is_dir());
        assert!(!report.source.path.join("PARTIAL").exists());
    }

    #[test]
    fn add_team_source_should_not_remove_an_unconfigured_git_checkout() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let checkout = paths.sources_dir.join("company").join("checkout");
        std::fs::create_dir_all(checkout.join(".git")).expect("git checkout should be created");
        std::fs::write(checkout.join("LOCAL"), "keep this work")
            .expect("local work marker should be written");

        let error = add_team_source_with_config_writer_and_cloner(
            &paths,
            "company",
            "https://example.invalid/company.git",
            SourceAddOptions::default(),
            false,
            store::write_config,
            |_, _| panic!("a preserved checkout must not be replaced"),
        )
        .expect_err("unconfigured Git checkout should require explicit recovery");

        assert!(matches!(error, DaloError::SourceCheckoutExists { .. }));
        assert!(checkout.join("LOCAL").is_file());
        assert!(error.to_string().contains("restore its source config"));
    }

    #[test]
    fn resolve_source_location_should_absolutize_local_paths_and_preserve_remotes() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let cwd = temp_dir.path().join("project");
        let colon_path = cwd.join("team:skills");
        std::fs::create_dir_all(&colon_path).expect("local colon path should be created");

        assert_eq!(resolve_source_location(".", &cwd), cwd.to_string_lossy());
        assert_eq!(
            resolve_source_location("../skills", &cwd),
            temp_dir.path().join("skills").to_string_lossy()
        );
        assert_eq!(
            resolve_source_location("team:skills", &cwd),
            colon_path.to_string_lossy()
        );
        assert_eq!(
            resolve_source_location("https://example.invalid/repo.git", &cwd),
            "https://example.invalid/repo.git"
        );
        assert_eq!(
            resolve_source_location("git@example.invalid:org/repo.git", &cwd),
            "git@example.invalid:org/repo.git"
        );
    }

    #[test]
    fn clone_source_checkout_should_sweep_interrupted_clone_dirs() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let repo = temp_dir.path().join("team-repo");
        create_git_repo(&repo);
        let source_dir = temp_dir.path().join("store/sources/company");
        let checkout = source_dir.join("checkout");
        for name in [".checkout-tmp-111", ".checkout-tmp-222"] {
            std::fs::create_dir_all(source_dir.join(name))
                .expect("interrupted clone dir should be created");
        }

        clone_source_checkout(&repo.to_string_lossy(), &checkout)
            .expect("source clone should succeed");

        assert!(checkout.join(".git").is_dir());
        assert!(!source_dir.join(".checkout-tmp-111").exists());
        assert!(!source_dir.join(".checkout-tmp-222").exists());
    }

    #[test]
    fn tracking_refresh_plan_should_deduplicate_checkouts_and_preserve_source_order() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let shared = temp_dir.path().join("shared");
        let broken = temp_dir.path().join("broken");
        fs::create_dir(&shared).expect("shared checkout should exist");
        fs::create_dir(&broken).expect("broken checkout should exist");
        let source = |id: &str, path: PathBuf| SourceConfig {
            id: id.to_owned(),
            kind: SourceKind::Team,
            path,
            subpath: None,
            priority: 10,
            namespace: None,
            enabled: true,
            trusted: true,
            url: Some(format!("https://example.invalid/{id}.git")),
            branch: None,
            update_policy: Some("track".to_owned()),
            selection: Vec::new(),
            declared_by: None,
            declared_ref: None,
        };
        let config = UserConfig {
            version: 1,
            settings: crate::config::Settings {
                autosync: false,
                sync_interval: None,
            },
            sources: vec![
                source("first", shared.clone()),
                source("broken", broken.clone()),
                source("second", shared.clone()),
            ],
            targets: Vec::new(),
            instructions: crate::config::InstructionConfig::default(),
            plugins: crate::config::PluginConfig::default(),
            plugin_policy: Vec::new(),
            project_selections: None,
        };
        let mut inspections = BTreeMap::new();

        let (fetch_paths, prepared) = prepare_tracking_refreshes(&config, |path| {
            *inspections.entry(path.to_path_buf()).or_insert(0_usize) += 1;
            if path == broken {
                Err(DaloError::Io(std::io::Error::other("inspection failed")))
            } else {
                Ok(false)
            }
        })
        .expect("inspection failures should degrade individual sources");

        assert_eq!(fetch_paths, vec![shared.clone()]);
        assert_eq!(inspections.get(&shared), Some(&1));
        assert_eq!(inspections.get(&broken), Some(&1));
        assert!(matches!(
            &prepared[0],
            PreparedTrackingSource::Fetch {
                source,
                fetch_index: 0
            } if source.id == "first"
        ));
        assert!(matches!(
            &prepared[1],
            PreparedTrackingSource::InspectionFailure { source, reason }
                if source.id == "broken" && reason.message.contains("inspection failed") && !reason.git_missing
        ));
        assert!(matches!(
            &prepared[2],
            PreparedTrackingSource::Fetch {
                source,
                fetch_index: 0
            } if source.id == "second"
        ));
    }

    #[test]
    fn refresh_tracking_sources_should_degrade_pull_failures_but_keep_going() {
        let source_path = PathBuf::from("/store/sources/company/checkout");
        let config = UserConfig {
            version: 1,
            settings: crate::config::Settings {
                autosync: false,
                sync_interval: None,
            },
            sources: vec![SourceConfig {
                id: "company".to_owned(),
                kind: SourceKind::Team,
                path: source_path.clone(),
                subpath: None,
                priority: 10,
                namespace: None,
                enabled: true,
                trusted: true,
                url: Some("https://example.invalid/company.git".to_owned()),
                branch: None,
                update_policy: Some("track".to_owned()),
                selection: Vec::new(),
                declared_by: None,
                declared_ref: None,
            }],
            targets: Vec::new(),
            instructions: crate::config::InstructionConfig::default(),
            plugins: crate::config::PluginConfig::default(),
            plugin_policy: Vec::new(),
            project_selections: None,
        };

        let failures = refresh_tracking_team_sources_with(
            &config,
            |_| Ok(false),
            |_| Err(DaloError::Io(std::io::Error::other("network unavailable"))),
        )
        .expect("an unavailable remote should be represented as a degraded source");

        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].id, "company");
        assert_eq!(failures[0].path, source_path);
        assert!(failures[0].reason.contains("network unavailable"));
    }

    #[test]
    fn refresh_tracking_sources_should_still_stop_for_a_dirty_checkout() {
        let config = UserConfig {
            version: 1,
            settings: crate::config::Settings {
                autosync: false,
                sync_interval: None,
            },
            sources: vec![SourceConfig {
                id: "company".to_owned(),
                kind: SourceKind::Team,
                path: PathBuf::from("/store/sources/company/checkout"),
                subpath: None,
                priority: 10,
                namespace: None,
                enabled: true,
                trusted: true,
                url: Some("https://example.invalid/company.git".to_owned()),
                branch: None,
                update_policy: Some("track".to_owned()),
                selection: Vec::new(),
                declared_by: None,
                declared_ref: None,
            }],
            targets: Vec::new(),
            instructions: crate::config::InstructionConfig::default(),
            plugins: crate::config::PluginConfig::default(),
            plugin_policy: Vec::new(),
            project_selections: None,
        };

        let error = refresh_tracking_team_sources_with(&config, |_| Ok(true), |_| Ok(()))
            .expect_err("dirty checkouts must still block sync");

        assert!(matches!(error, DaloError::DirtySource { .. }));
    }

    #[test]
    fn source_provenance_should_distinguish_manifest_management_and_redact_origin() {
        let source = SourceConfig {
            id: "company.marketing".to_owned(),
            kind: SourceKind::Catalog,
            path: PathBuf::from("/missing/checkout"),
            subpath: None,
            priority: 11,
            namespace: None,
            enabled: true,
            trusted: false,
            url: Some("https://user:secret@example.com/marketing.git".to_owned()),
            branch: None,
            update_policy: Some("manifest".to_owned()),
            selection: vec!["copy".to_owned()],
            declared_by: Some("company".to_owned()),
            declared_ref: Some("main".to_owned()),
        };
        let lock = SourceLock {
            schema_version: catalog::SOURCE_LOCK_SCHEMA_VERSION,
            catalogs: vec![catalog::CatalogLock {
                source_id: source.id.clone(),
                commit: "0123456789abcdef".to_owned(),
                selected: Vec::new(),
                inventory: Vec::new(),
            }],
        };

        let provenance = source_provenance(&source, Some(&lock));

        assert_eq!(provenance.management, SourceManagement::TeamManifest);
        assert_eq!(provenance.declared_by.as_deref(), Some("company"));
        assert_eq!(
            provenance.origin_url.as_deref(),
            Some("https://***@example.com/marketing.git")
        );
        let origin = provenance
            .origin_url
            .as_deref()
            .expect("origin should exist");
        assert!(!origin.contains("user"));
        assert!(!origin.contains("secret"));
        assert_eq!(provenance.requested_ref.as_deref(), Some("main"));
        assert_eq!(
            provenance.resolved_commit.as_deref(),
            Some("0123456789abcdef")
        );
        assert!(provenance.checkout_commit.is_none());
    }

    #[test]
    fn add_team_source_should_persist_source_without_leftovers_on_success() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let repo = temp_dir.path().join("team-repo");
        create_git_repo(&repo);
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);

        let report = add_team_source(&paths, "company", &repo.to_string_lossy(), None, false)
            .expect("add should succeed against a local repo");

        // The checkout exists and a second add of the same id is rejected as a
        // clean duplicate rather than tripping over a stale checkout.
        assert!(report.source.path.join(".git").is_dir());
        let second = add_team_source(&paths, "company", &repo.to_string_lossy(), None, false)
            .expect_err("a second add of the same id should be a clean duplicate error");
        assert!(matches!(second, DaloError::SourceAlreadyExists { .. }));
    }

    fn create_git_repo(repo: &Path) {
        std::fs::create_dir_all(repo).expect("repo dir should be created");
        run_git(repo, &["init", "-q"]);
        run_git(repo, &["config", "user.email", "test@example.com"]);
        run_git(repo, &["config", "user.name", "Test"]);
        std::fs::write(repo.join("README.md"), "# Repo\n").expect("file should be written");
        run_git(repo, &["add", "."]);
        run_git(
            repo,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "initial",
            ],
        );
    }

    fn run_git(repo: &Path, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(repo)
            .args(args)
            .status()
            .expect("git should run");
        assert!(status.success(), "git {args:?} should succeed");
    }
    #[test]
    fn head_cache_prefetch_should_match_serial_head_reads() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        store::init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        for id in ["alpha", "beta"] {
            let remote = temp.path().join(format!("{id}-remote"));
            create_git_repo(&remote);
            add_team_source(&paths, id, remote.to_str().unwrap(), None, false).unwrap();
        }
        let config = store::read_config(&paths).unwrap();
        let source = |id: &str| {
            config
                .sources
                .iter()
                .find(|source| source.id == id)
                .unwrap()
                .clone()
        };
        let alpha = source("alpha");
        let beta = source("beta");
        let mut missing = alpha.clone();
        missing.id = "missing".to_owned();
        missing.path = temp.path().join("missing-checkout");

        let mut cache = SourceHeadCache::default();
        cache.prefetch(&[&alpha, &beta, &alpha, &missing]);

        for checkout in [&alpha, &beta, &missing] {
            assert!(cache.has_resolved(&checkout.path));
            assert_eq!(
                cache
                    .resolve_result(checkout)
                    .map_err(|error| (error.message, error.git_missing)),
                git::rev_parse_head(&checkout.path).map_err(|error| {
                    let error = SourceHeadError::from(error);
                    (error.message, error.git_missing)
                })
            );
        }
    }

    #[test]
    fn source_namespace_should_use_portable_skill_name_rules() {
        assert_eq!(
            validate_source_namespace(Some("company-tools")).expect("valid namespace"),
            Some("company-tools".to_owned())
        );
        assert_eq!(
            validate_source_namespace(None).expect("missing namespace is allowed"),
            None
        );
        assert!(validate_source_namespace(Some("Company Tools")).is_err());
        assert!(validate_source_namespace(Some(".company")).is_err());
    }

    #[test]
    fn plan_remove_source_blocks_dirty_or_unpushed_checkout_unless_forced_or_kept() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        store::init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        let remote = temp.path().join("remote");
        create_git_repo(&remote);
        add_team_source(&paths, "team", remote.to_str().unwrap(), None, false).unwrap();
        let checkout = paths.sources_dir.join("team/checkout");

        // Unpushed local commit blocks removal by default.
        std::fs::write(checkout.join("local.txt"), "work\n").unwrap();
        run_git(&checkout, &["config", "user.email", "test@example.com"]);
        run_git(&checkout, &["config", "user.name", "Test"]);
        run_git(&checkout, &["add", "local.txt"]);
        run_git(
            &checkout,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "local work",
            ],
        );
        let err = plan_remove_source(&paths, "team", false, false).unwrap_err();
        assert!(err.to_string().contains("unpushed local commits"), "{err}");
        // --keep-checkout or --force permits planning removal.
        assert!(plan_remove_source(&paths, "team", true, false).is_ok());
        assert!(plan_remove_source_with_force(&paths, "team", false, true, false).is_ok());
    }
}
