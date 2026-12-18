//! Team-owned composition manifests.
//!
//! A tracking team source may contain `dalo.toml`. The manifest turns pinned
//! external catalogs into ordinary resolver inputs while keeping execution
//! approval in each user's local store.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::{self, AuditOptions, AuditReport};
use crate::catalog::{self, CatalogLock, DriftCode, DriftEntry};
use crate::config::UserConfig;
use crate::error::{DaloError, DaloResult};
use crate::git;
use crate::inventory::{self, SkillRecord};
use crate::source::{self, SourceConfig, SourceKind};
use crate::store::{self, StorePaths};

/// Team manifest filename at the root of a team source.
pub const TEAM_MANIFEST_FILE: &str = "dalo.toml";
/// Default team manifest schema version for new manifests without scoped catalogs.
pub const TEAM_MANIFEST_SCHEMA_VERSION: u32 = 1;
/// Schema version that adds scoped catalog checkouts.
pub const SCOPED_CATALOG_SCHEMA_VERSION: u32 = 2;
/// Schema version that adds explicit per-catalog branch tracking.
pub const TRACKING_CATALOG_SCHEMA_VERSION: u32 = 3;

/// How a team catalog resolves its declared version.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogUpdatePolicy {
    /// Resolve once and retain the local exact commit until the declaration changes.
    #[default]
    Pin,
    /// Fetch the declared branch on every real sync, accepting only fast-forwards.
    Track,
}

impl CatalogUpdatePolicy {
    fn is_pin(&self) -> bool {
        *self == Self::Pin
    }

    /// Stable human-readable policy label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pin => "pin",
            Self::Track => "track",
        }
    }
}
/// Safety cap for reading a team `dalo.toml`. A tracked manifest is small even
/// with many catalogs; a multi-megabyte file shipped in a team repo is treated
/// as hostile rather than parsed, mirroring the skill-frontmatter read cap.
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

fn default_schema_version() -> u32 {
    TEAM_MANIFEST_SCHEMA_VERSION
}

/// Human-authored team composition manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamManifest {
    /// Manifest schema version. Omitted manifests are interpreted as v1 for
    /// compatibility with the original RFC example.
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Optional descriptive source metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ManifestSource>,
    /// External multi-skill repositories composed into this team source.
    #[serde(default, rename = "catalog")]
    pub catalogs: Vec<ManifestCatalog>,
    /// Passive portable plugin selections authored by this stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<ManifestSelection>,
}

/// Authored stack selections.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManifestSelection {
    /// Source-qualified plugin selections.
    pub plugins: Vec<ManifestPluginSelection>,
}

/// One source-qualified plugin selected by an authored stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestPluginSelection {
    /// `<source-id>:<selector>` reference.
    #[serde(rename = "ref")]
    pub reference: String,
    /// Stack requirement strength.
    pub requirement: StackRequirement,
}

/// Authored stack selection strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackRequirement {
    /// Absence or decline makes the stack incomplete.
    Required,
    /// Absence or decline remains visible but does not invalidate the stack.
    Recommended,
}

/// Optional descriptive metadata retained for RFC compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestSource {
    /// Expected source ID, when the repository wants to assert it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Human-readable source name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Descriptive source kind; currently informational.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// One external catalog declared by a team source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestCatalog {
    /// ID local to the team manifest. The persisted source is namespaced with
    /// the declaring team source ID.
    pub id: String,
    /// Git clone URL or a local path relative to the team checkout.
    pub url: String,
    /// Git commit, tag, or ref to pin. `ref` is accepted as an RFC-compatible
    /// alias; `version` is the preferred user-facing spelling.
    #[serde(alias = "ref")]
    pub version: String,
    /// Explicit branch tracking; omitted declarations retain their existing pin behavior.
    #[serde(
        default,
        rename = "update",
        alias = "update_policy",
        skip_serializing_if = "CatalogUpdatePolicy::is_pin"
    )]
    pub update_policy: CatalogUpdatePolicy,
    /// Repository-relative directory to materialize from a shallow, blob-filtered checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Include/exclude filters. Empty means all. If any `+` or bare entry
    /// exists, the base set is empty; otherwise the base set is all. `-`
    /// always wins.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Optional global resolver priority. By default the catalog follows its
    /// declaring team source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    /// Optional prefix applied to every materialized skill from this catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// Inputs for adding one pinned catalog declaration to a team manifest.
pub struct AddTeamCatalogOptions<'a> {
    /// Git commit, tag, or ref to pin.
    pub version: &'a str,
    /// Follow the version as a branch on every real sync.
    pub track: bool,
    /// Optional repository-relative skill directory.
    pub path: Option<&'a str>,
    /// Include/exclude filters.
    pub skills: &'a [String],
    /// Optional global resolver priority.
    pub priority: Option<i32>,
    /// Optional materialization prefix for this catalog's skills.
    pub namespace: Option<&'a str>,
    /// Preview without writing the manifest.
    pub dry_run: bool,
}

/// Team-manifest management action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamManifestAction {
    /// Created a new manifest.
    Initialized,
    /// Existing matching manifest needed no change.
    Unchanged,
    /// Added one catalog declaration.
    CatalogAdded,
    /// Replaced one catalog's skill filters.
    CatalogSkillsUpdated,
    /// Changed one catalog's requested version.
    CatalogVersionUpdated,
    /// Removed one catalog declaration.
    CatalogRemoved,
}

impl TeamManifestAction {
    /// Stable text label used by the human CLI.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Initialized => "initialized",
            Self::Unchanged => "unchanged",
            Self::CatalogAdded => "catalog_added",
            Self::CatalogSkillsUpdated => "catalog_skills_updated",
            Self::CatalogVersionUpdated => "catalog_version_updated",
            Self::CatalogRemoved => "catalog_removed",
        }
    }

    /// Human label for a no-write preview.
    #[must_use]
    pub const fn planned_str(self) -> &'static str {
        match self {
            Self::Initialized => "initialize",
            Self::Unchanged => "leave_unchanged",
            Self::CatalogAdded => "add_catalog",
            Self::CatalogSkillsUpdated => "update_catalog_skills",
            Self::CatalogVersionUpdated => "update_catalog_version",
            Self::CatalogRemoved => "remove_catalog",
        }
    }
}

/// Result of a team-manifest management mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamManifestMutationReport {
    /// Manifest path.
    pub path: PathBuf,
    /// Applied or planned action.
    pub action: TeamManifestAction,
    /// Catalog affected by the action, when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    /// Whether this was a no-write preview.
    pub dry_run: bool,
    /// Non-blocking validation or portability warnings for this mutation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Resulting manifest.
    pub manifest: TeamManifest,
}

/// Read-only view of a team manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamManifestView {
    /// Manifest path.
    pub path: PathBuf,
    /// Parsed manifest.
    pub manifest: TeamManifest,
}

/// Reviewed plan or applied update for one team-owned catalog pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamCatalogUpdateReport {
    /// Manifest path.
    pub path: PathBuf,
    /// Catalog ID local to the team manifest.
    pub catalog_id: String,
    /// Previous requested version from the manifest.
    pub old_version: String,
    /// Previous version resolved to an exact commit.
    pub old_commit: String,
    /// User-requested upstream branch, tag, or ref.
    pub from_ref: String,
    /// Candidate ref resolved to the exact commit written on success.
    pub candidate_commit: String,
    /// Selected-skill inventory changes.
    pub outcomes: Vec<DriftEntry>,
    /// Deterministic audits for candidate selected skills.
    pub audits: Vec<AuditReport>,
    /// Reason accepting blocking audit findings for this exact candidate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_risk_reason: Option<String>,
    /// Reasons preventing the manifest update.
    pub blocking_reasons: Vec<String>,
    /// Whether this was a no-write preview.
    pub dry_run: bool,
    /// Whether `dalo.toml` was changed.
    pub updated: bool,
    /// Branch submitted for review, when PR mode creates or resumes a proposal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// GitHub pull request containing this proposal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request_url: Option<String>,
    /// Resulting or currently persisted manifest.
    pub manifest: TeamManifest,
}

/// Summary of one manifest reconciliation pass.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ManifestReconcileReport {
    /// Manifest-derived sources added or changed.
    pub configured: Vec<String>,
    /// Manifest-derived sources no longer declared.
    pub removed: Vec<String>,
    /// Per-catalog policy and exact commit selected by this pass.
    pub catalogs: Vec<ManifestCatalogSyncReport>,
    /// Catalogs skipped because their declared skill selectors do not resolve.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub degraded: Vec<DegradedTeamCatalog>,
}

/// Team catalog whose declared skill selectors do not resolve.
///
/// Sync skips such a catalog instead of failing every other source: a catalog
/// that was synced before keeps its previous commit and selection, and a new
/// catalog is not added until the declaration is fixed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DegradedTeamCatalog {
    /// Namespaced source ID derived from the team and catalog IDs.
    pub source_id: String,
    /// Team source that declares the catalog.
    pub team_id: String,
    /// Catalog ID local to the team manifest.
    pub catalog_id: String,
    /// Managed catalog checkout path.
    pub path: PathBuf,
    /// Whether an earlier sync configured this catalog, so its previous
    /// selection is still active.
    pub configured: bool,
    /// Why the declared selection could not be applied, with the next step.
    pub reason: String,
}

impl DegradedTeamCatalog {
    fn new(
        team: &SourceConfig,
        declaration: &ManifestCatalog,
        source_id: &str,
        path: PathBuf,
        configured: bool,
        error: &DaloError,
    ) -> Self {
        let consequence = if configured {
            "the previous selection stays active"
        } else {
            "the catalog is not added"
        };
        Self {
            source_id: source_id.to_owned(),
            team_id: team.id.clone(),
            catalog_id: declaration.id.clone(),
            path,
            configured,
            reason: format!(
                "team `{}` catalog `{}` skill selectors do not resolve at `{}`, so sync skips it and {consequence}: {error}; fix the selectors with `dalo team catalog skills {} <filter>...` in the team repository, push `{TEAM_MANIFEST_FILE}`, then run `dalo sync`",
                team.id, declaration.id, declaration.version, declaration.id
            ),
        }
    }
}

/// Schema version of `team-catalog-failures.toml`.
const TEAM_CATALOG_FAILURES_SCHEMA_VERSION: u32 = 1;

/// Store-internal record of the team catalog declarations the last real sync
/// skipped (`team-catalog-failures.toml`).
///
/// A skipped catalog keeps its previous checkout, which may still resolve its
/// old selection, so `doctor` and `status` could not rediscover the failure
/// from local state alone. Sync rewrites the file after every reconciliation
/// and removes it once every declaration reconciles.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct TeamCatalogFailures {
    schema_version: u32,
    #[serde(default, rename = "failure")]
    failures: Vec<TeamCatalogFailure>,
}

/// One skipped declaration, bound to the declaration that failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TeamCatalogFailure {
    source_id: String,
    team_id: String,
    catalog_id: String,
    /// Declared version or tracked branch at the time of the failure.
    version: String,
    /// Declared filters at the time of the failure.
    #[serde(default)]
    skills: Vec<String>,
    /// Whether the catalog was configured, so its previous selection stayed.
    configured: bool,
    reason: String,
}

fn write_team_catalog_failures(
    paths: &StorePaths,
    degraded: &[(DegradedTeamCatalog, ManifestCatalog)],
) -> DaloResult<()> {
    if degraded.is_empty() {
        return match fs::remove_file(&paths.team_catalog_failures_file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        };
    }
    let failures = TeamCatalogFailures {
        schema_version: TEAM_CATALOG_FAILURES_SCHEMA_VERSION,
        failures: degraded
            .iter()
            .map(|(catalog, declaration)| TeamCatalogFailure {
                source_id: catalog.source_id.clone(),
                team_id: catalog.team_id.clone(),
                catalog_id: catalog.catalog_id.clone(),
                version: declaration.version.clone(),
                skills: declaration.skills.clone(),
                configured: catalog.configured,
                reason: catalog.reason.clone(),
            })
            .collect(),
    };
    store::write_toml_atomic(&paths.team_catalog_failures_file, &failures)
}

/// Read the recorded failures; an unreadable or unknown record reads as empty,
/// because it only adds diagnostics and the next sync rewrites it.
fn read_team_catalog_failures(paths: &StorePaths) -> Vec<TeamCatalogFailure> {
    fs::read_to_string(&paths.team_catalog_failures_file)
        .ok()
        .and_then(|content| toml::from_str::<TeamCatalogFailures>(&content).ok())
        .filter(|record| record.schema_version == TEAM_CATALOG_FAILURES_SCHEMA_VERSION)
        .map(|record| record.failures)
        .unwrap_or_default()
}

/// Exact local result of resolving one manifest catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestCatalogSyncReport {
    /// Namespaced source ID.
    pub source_id: String,
    /// Requested update policy.
    pub update_policy: CatalogUpdatePolicy,
    /// Requested branch, tag, or commit.
    pub requested_ref: String,
    /// Previous local pin, absent on first acquisition.
    pub old_commit: Option<String>,
    /// Exact commit used for resolution; on dry-run this is the existing local pin.
    pub commit: String,
    /// Whether this invocation checked upstream for this declaration.
    pub upstream_checked: bool,
}

/// Describe existing local catalog pins without consulting upstream.
pub fn preview_catalog_reports(
    paths: &StorePaths,
    config: &UserConfig,
) -> DaloResult<Vec<ManifestCatalogSyncReport>> {
    let lock = catalog::read_source_lock(paths)?;
    Ok(config
        .sources
        .iter()
        .filter_map(|source| {
            source.declared_by.as_ref()?;
            let locked = lock.catalog(&source.id)?;
            Some(ManifestCatalogSyncReport {
                source_id: source.id.clone(),
                update_policy: if source.update_policy.as_deref() == Some("manifest-track") {
                    CatalogUpdatePolicy::Track
                } else {
                    CatalogUpdatePolicy::Pin
                },
                requested_ref: source.declared_ref.clone().unwrap_or_default(),
                old_commit: Some(locked.commit.clone()),
                commit: locked.commit.clone(),
                upstream_checked: false,
            })
        })
        .collect())
}

/// Rollback state retained until the enclosing sync commits materialization and
/// the resolved user lock.
#[derive(Debug, Clone)]
pub struct ManifestRollback {
    original_config: UserConfig,
    original_lock: catalog::SourceLock,
    original_approvals: store::ApprovalsFile,
    checkout_commits: Vec<(PathBuf, String)>,
    replaced_checkouts: Vec<CheckoutReplacement>,
    /// Directories this reconciliation created for new checkouts; only these
    /// are removed on rollback, never content that existed before.
    created_paths: Vec<PathBuf>,
}

impl ManifestRollback {
    /// The resolved lock now refers to the replacement checkout, so only its
    /// old, clean copy can be discarded.
    pub fn commit(self) {
        cleanup_replaced_checkouts(&self.replaced_checkouts);
    }

    /// Restore manifest-owned state after a later sync boundary fails.
    pub fn rollback(self, paths: &StorePaths) -> DaloResult<()> {
        let mut errors = Vec::new();
        for (checkout, commit) in self.checkout_commits.iter().rev() {
            if let Err(error) = git::checkout_detached(checkout, commit) {
                errors.push(format!("checkout `{}`: {error}", checkout.display()));
            }
        }
        for replacement in self.replaced_checkouts.iter().rev() {
            if let Err(error) = replacement.rollback() {
                errors.push(format!(
                    "replaced checkout `{}`: {error}",
                    replacement.checkout.display()
                ));
            }
        }
        for created in &self.created_paths {
            if let Err(error) = fs::remove_dir_all(created)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                errors.push(format!("new checkout `{}`: {error}", created.display()));
            }
        }
        if let Err(error) = store::write_config(paths, &self.original_config) {
            errors.push(format!("config: {error}"));
        }
        if let Err(error) = catalog::write_source_lock(paths, &self.original_lock) {
            errors.push(format!("source lock: {error}"));
        }
        if let Err(error) = store::write_approvals(paths, &self.original_approvals) {
            errors.push(format!("approvals: {error}"));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(DaloError::Io(std::io::Error::other(format!(
                "manifest rollback incomplete: {}",
                errors.join("; ")
            ))))
        }
    }
}

/// Best-effort garbage collection for checkouts whose declarations disappeared.
///
/// Durable config, lock, approval, and materialization state is committed before
/// this runs. Checkouts with uncommitted/untracked files or unpushed commits, or
/// directories that collide case-insensitively with a still-configured source,
/// are kept intact as inspectable debris and reported in the returned warnings.
pub fn cleanup_removed_checkouts(paths: &StorePaths, source_ids: &[String]) {
    let _ = cleanup_removed_checkouts_checked(paths, source_ids, &[]);
}

/// Checked variant of [`cleanup_removed_checkouts`] that preserves dirty or
/// unpushed checkouts and returns human-readable warnings for each kept path.
pub fn cleanup_removed_checkouts_checked(
    paths: &StorePaths,
    source_ids: &[String],
    remaining_source_ids: &[String],
) -> Vec<String> {
    let mut warnings = Vec::new();
    let remaining_folded = remaining_source_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    for source_id in source_ids {
        if remaining_folded.contains(&source_id.to_ascii_lowercase()) {
            warnings.push(format!(
                "kept checkout directory for removed catalog `{source_id}` because another active source shares its case-folded path"
            ));
            continue;
        }
        let source_dir = paths.sources_dir.join(source_id);
        let checkout = source_dir.join("checkout");
        match git::checkout_has_unsaved_work(&checkout) {
            Ok(Some(detail)) => {
                warnings.push(format!(
                    "kept removed catalog checkout `{}` because it contains {detail}",
                    checkout.display()
                ));
                continue;
            }
            Err(error) => {
                warnings.push(format!(
                    "kept removed catalog checkout `{}` because its Git state could not be verified: {error}",
                    checkout.display()
                ));
                continue;
            }
            Ok(None) => {}
        }
        let _ = fs::remove_dir_all(source_dir);
    }
    warnings
}

/// Create a `dalo.toml` in a team repository.
pub fn init_team_manifest(
    repo: &Path,
    source_id: &str,
    name: Option<&str>,
    dry_run: bool,
) -> DaloResult<TeamManifestMutationReport> {
    if !source::is_valid_source_id(source_id) {
        return Err(DaloError::InvalidSourceId {
            id: source_id.to_owned(),
            reason: "must match `[A-Za-z0-9._-]+`".to_owned(),
        });
    }
    let path = team_manifest_path(repo)?;
    if path.exists() {
        reject_symlinked_manifest(&path)?;
        let manifest = read_managed_manifest(&path)?;
        let existing_id = manifest
            .source
            .as_ref()
            .and_then(|source| source.id.as_deref());
        if existing_id != Some(source_id) {
            return Err(DaloError::StateError {
                reason: format!(
                    "team manifest `{}` already exists for source `{}`",
                    path.display(),
                    existing_id.unwrap_or("<missing>")
                ),
            });
        }
        return Ok(TeamManifestMutationReport {
            path,
            action: TeamManifestAction::Unchanged,
            catalog_id: None,
            dry_run,
            warnings: Vec::new(),
            manifest,
        });
    }

    let manifest = TeamManifest {
        schema_version: TEAM_MANIFEST_SCHEMA_VERSION,
        source: Some(ManifestSource {
            id: Some(source_id.to_owned()),
            name: name.map(str::to_owned),
            kind: Some("team".to_owned()),
        }),
        catalogs: Vec::new(),
        selection: None,
    };
    if !dry_run {
        write_manifest_atomic(&path, &manifest)?;
    }
    Ok(TeamManifestMutationReport {
        path,
        action: TeamManifestAction::Initialized,
        catalog_id: None,
        dry_run,
        warnings: Vec::new(),
        manifest,
    })
}

/// Read a team repository's manifest for display.
pub fn show_team_manifest(repo: &Path) -> DaloResult<TeamManifestView> {
    let path = team_manifest_path(repo)?;
    let manifest = read_managed_manifest(&path)?;
    Ok(TeamManifestView { path, manifest })
}

/// Read and validate a manifest from an already configured team checkout.
pub fn load_team_manifest(repo: &Path, team_id: &str) -> DaloResult<TeamManifest> {
    let path = repo.join(TEAM_MANIFEST_FILE);
    let manifest = read_manifest(&path)?.ok_or_else(|| DaloError::StateError {
        reason: format!("team manifest `{}` does not exist", path.display()),
    })?;
    validate_manifest(team_id, &path, &manifest)?;
    Ok(manifest)
}

/// Add one pinned catalog declaration to a team manifest.
pub fn add_team_catalog(
    repo: &Path,
    id: &str,
    url: &str,
    options: AddTeamCatalogOptions<'_>,
) -> DaloResult<TeamManifestMutationReport> {
    if !source::is_valid_source_id(id) {
        return Err(DaloError::InvalidSourceId {
            id: id.to_owned(),
            reason: "must match `[A-Za-z0-9._-]+`".to_owned(),
        });
    }
    let manifest_path = team_manifest_path(repo)?;
    let manifest_root = manifest_path
        .parent()
        .expect("team manifest path has a parent");
    let location = source::resolve_source_location(url, manifest_root);
    git::validate_remote_url(&location)?;
    git::preflight_clone_source(&location, manifest_root)?;
    git::validate_manifest_revision(options.version)?;
    if let Some(path) = options.path {
        if git::validate_project_skill_path(path)?.is_none() {
            return Err(DaloError::InvalidArgument {
                reason: "team catalog path must name a repository subdirectory".to_owned(),
            });
        }
        git::validate_full_pinned_commit(options.version)?;
    }
    validate_filters(options.skills)?;
    let namespace = source::validate_source_namespace(options.namespace)?;
    let mut report = mutate_team_manifest_checked(
        repo,
        TeamManifestAction::CatalogAdded,
        Some(id),
        options.dry_run,
        |manifest| {
            if let Some(existing) = manifest
                .catalogs
                .iter()
                .find(|catalog| catalog.id.eq_ignore_ascii_case(id))
            {
                return Err(DaloError::SourceAlreadyExists {
                    source_id: existing.id.clone(),
                });
            }
            manifest.catalogs.push(ManifestCatalog {
                id: id.to_owned(),
                url: url.to_owned(),
                version: options.version.to_owned(),
                update_policy: if options.track {
                    CatalogUpdatePolicy::Track
                } else {
                    CatalogUpdatePolicy::Pin
                },
                path: options.path.map(str::to_owned),
                skills: deduplicate_filters(options.skills),
                priority: options.priority,
                namespace,
            });
            if options.track {
                manifest.schema_version =
                    manifest.schema_version.max(TRACKING_CATALOG_SCHEMA_VERSION);
            } else if options.path.is_some() {
                manifest.schema_version =
                    manifest.schema_version.max(SCOPED_CATALOG_SCHEMA_VERSION);
            }
            manifest
                .catalogs
                .sort_by(|left, right| left.id.cmp(&right.id));
            Ok(())
        },
        |path, manifest| verify_catalog_selectors(path, manifest, id),
    )?;
    if Path::new(url).is_absolute() {
        report.warnings.push(format!(
            "catalog path `{url}` is absolute and will not be portable to other team checkouts; use a path relative to the team repository or a Git URL"
        ));
    } else if git::looks_like_remote_location(&location) && options.skills.is_empty() {
        // Without filters nothing was verified, so the URL was never contacted.
        report.warnings.push(format!(
            "catalog URL `{}` was not contacted; `dalo sync` will verify repository access",
            git::display_remote_url(url)
        ));
    }
    Ok(report)
}

/// Replace one catalog declaration's include/exclude filters.
pub fn set_team_catalog_skills(
    repo: &Path,
    id: &str,
    skills: &[String],
    dry_run: bool,
) -> DaloResult<TeamManifestMutationReport> {
    validate_filters(skills)?;
    mutate_team_manifest_checked(
        repo,
        TeamManifestAction::CatalogSkillsUpdated,
        Some(id),
        dry_run,
        |manifest| {
            manifest_catalog_mut(manifest, id)?.skills = deduplicate_filters(skills);
            Ok(())
        },
        |path, manifest| verify_catalog_selectors(path, manifest, id),
    )
}

/// Change one catalog declaration's requested Git version.
pub fn set_team_catalog_version(
    repo: &Path,
    id: &str,
    version: &str,
    dry_run: bool,
) -> DaloResult<TeamManifestMutationReport> {
    git::validate_manifest_revision(version)?;
    mutate_team_manifest_checked(
        repo,
        TeamManifestAction::CatalogVersionUpdated,
        Some(id),
        dry_run,
        |manifest| {
            let catalog = manifest_catalog_mut(manifest, id)?;
            catalog.version = version.to_owned();
            catalog.update_policy = CatalogUpdatePolicy::Pin;
            Ok(())
        },
        |path, manifest| verify_catalog_selectors(path, manifest, id),
    )
}

/// Opt an existing catalog into following a branch on every real sync.
pub fn set_team_catalog_tracking(
    repo: &Path,
    id: &str,
    branch: &str,
    dry_run: bool,
) -> DaloResult<TeamManifestMutationReport> {
    git::validate_tracking_branch(branch)?;
    mutate_team_manifest_checked(
        repo,
        TeamManifestAction::CatalogVersionUpdated,
        Some(id),
        dry_run,
        |manifest| {
            let catalog = manifest_catalog_mut(manifest, id)?;
            catalog.version = branch.to_owned();
            catalog.update_policy = CatalogUpdatePolicy::Track;
            manifest.schema_version = manifest.schema_version.max(TRACKING_CATALOG_SCHEMA_VERSION);
            Ok(())
        },
        |path, manifest| verify_catalog_selectors(path, manifest, id),
    )
}

/// Resolve an upstream ref, audit the candidate, and write its exact commit.
pub fn update_team_catalog_pin(
    repo: &Path,
    id: &str,
    from_ref: &str,
    dry_run: bool,
    accept_risk: Option<&str>,
) -> DaloResult<TeamCatalogUpdateReport> {
    let requested_risk_reason = accept_risk
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_owned);
    if accept_risk.is_some() && requested_risk_reason.is_none() {
        return Err(DaloError::InvalidArgument {
            reason: "--accept-risk requires a non-empty reason".to_owned(),
        });
    }
    git::validate_manifest_revision(from_ref)?;
    let path = team_manifest_path(repo)?;
    reject_symlinked_manifest(&path)?;
    let manifest = read_managed_manifest(&path)?;
    let declaration = manifest
        .catalogs
        .iter()
        .find(|catalog| catalog.id == id)
        .cloned()
        .ok_or_else(|| manifest_catalog_not_found(id, &manifest.catalogs))?;
    if declaration.update_policy == CatalogUpdatePolicy::Track {
        return Err(DaloError::StateError {
            reason: format!(
                "catalog `{id}` tracks a branch; use `dalo team catalog version {id} <commit>` to return to a fixed pin before proposing a pin update"
            ),
        });
    }
    let team_id = manifest
        .source
        .as_ref()
        .and_then(|source| source.id.as_deref())
        .expect("managed manifest validation requires a source id");
    let source_id = derived_source_id(team_id, id);
    let manifest_root = path.parent().expect("team manifest path has a parent");
    let location = source::resolve_source_location(&declaration.url, manifest_root);
    git::validate_remote_url(&location)?;

    let temp = tempfile::tempdir()?;
    let checkout = temp.path().join("checkout");
    let scope = declaration.path.as_deref();
    git::clone_repo_with_scope(&location, &checkout, scope)?;
    git::fetch_upstream(&checkout)?;
    let old_commit = git::resolve_manifest_revision(&checkout, &declaration.version)?;
    let candidate_commit =
        git::resolve_manifest_revision(&checkout, from_ref).map_err(|error| {
            if git::revision_is_missing(&checkout, from_ref) {
                DaloError::StateError {
                    reason: format!(
                        "ref `{from_ref}` was not found in `{}`; use a branch, tag, or commit",
                        git::display_remote_url(&location)
                    ),
                }
            } else {
                error
            }
        })?;
    let mut blocking_reasons = Vec::new();
    if old_commit != candidate_commit
        && git::revision_count(&checkout, &candidate_commit, &old_commit)? != 0
    {
        blocking_reasons.push(format!(
            "candidate commit {} is not a fast-forward from current commit {}",
            short_commit(&candidate_commit),
            short_commit(&old_commit)
        ));
    }

    let scan_revision = |commit: &str| {
        git::checkout_detached(&checkout, commit)?;
        if let Some(path) = scope {
            // A sparse checkout can succeed with no files after a directory move.
            git::resolve_project_skill_scope(&checkout, Some(path))?;
        }
        scan_team_catalog(&source_id, &checkout)
    };
    let old_scan = scan_revision(&old_commit)?;
    // A declaration that is already broken is a finding of the review, not a
    // reason to abort it: members skip that catalog until it is fixed.
    let selection_before = match apply_skill_filters(
        &source_id,
        &checkout,
        &old_scan.skills,
        &declaration.skills,
        scope,
    ) {
        Ok(selection) => selection,
        Err(error) => {
            blocking_reasons.push(format!("current selection is invalid: {error}"));
            Vec::new()
        }
    };
    let old_inventory = catalog::catalog_inventory(&checkout, &selection_before)?;

    let candidate_scan = scan_revision(&candidate_commit)?;
    let selection_after = match apply_skill_filters(
        &source_id,
        &checkout,
        &candidate_scan.skills,
        &declaration.skills,
        scope,
    ) {
        Ok(selection) => selection,
        Err(error) => {
            blocking_reasons.push(format!("candidate selection is invalid: {error}"));
            selection_before.clone()
        }
    };
    let candidate_inventory = catalog::catalog_inventory(&checkout, &selection_after)?;
    let outcomes =
        catalog::compare_catalog_inventory(&old_inventory, &selection_before, &candidate_inventory);
    for outcome in &outcomes {
        if outcome.code == DriftCode::SelectedRemoved {
            blocking_reasons.push(format!(
                "selected skill `{}` was removed; update filters explicitly before changing the pin",
                outcome.skill
            ));
        }
    }
    let audit_paths = StorePaths::new(temp.path().join("audit-context"));
    let mut audits = audit_candidate_selection(
        &audit_paths,
        &source_id,
        &checkout,
        &candidate_scan.skills,
        &selection_after,
        requested_risk_reason.as_deref(),
    )?;
    let mut accepted_risk_reason = None;
    for report in &audits {
        if report.is_blocking() {
            blocking_reasons.push(format!(
                "security audit blocks candidate skill `{}`",
                report.source_ref
            ));
        }
    }
    for report in &mut audits {
        if report.status != audit::AuditStatus::Blocked {
            // `--accept-risk` is scoped to blocking findings only. Do not
            // attach an acceptance marker to clean or review-level reports.
            report.risk_acceptance = None;
        } else if report.risk_acceptance.is_some() {
            accepted_risk_reason.clone_from(&requested_risk_reason);
        }
    }
    blocking_reasons.sort();
    blocking_reasons.dedup();

    let mut resulting_manifest = manifest.clone();
    let pin_change = declaration.version != candidate_commit;
    let updated = !dry_run && pin_change && blocking_reasons.is_empty();
    if updated {
        let report = mutate_team_manifest(
            repo,
            TeamManifestAction::CatalogVersionUpdated,
            Some(id),
            false,
            |current| {
                let catalog = manifest_catalog_mut(current, id)?;
                if catalog != &declaration {
                    return Err(DaloError::StateError {
                        reason: format!(
                            "team manifest catalog `{id}` changed while its update was being reviewed; retry against the current declaration"
                        ),
                    });
                }
                catalog.version.clone_from(&candidate_commit);
                Ok(())
            },
        )?;
        resulting_manifest = report.manifest;
    } else if dry_run && pin_change && blocking_reasons.is_empty() {
        manifest_catalog_mut(&mut resulting_manifest, id)?
            .version
            .clone_from(&candidate_commit);
    }

    Ok(TeamCatalogUpdateReport {
        path,
        catalog_id: id.to_owned(),
        old_version: declaration.version,
        old_commit,
        from_ref: from_ref.to_owned(),
        candidate_commit,
        outcomes,
        audits,
        accepted_risk_reason,
        blocking_reasons,
        dry_run,
        updated,
        branch: None,
        pull_request_url: None,
        manifest: resulting_manifest,
    })
}

/// Remove one catalog declaration from a team manifest.
pub fn remove_team_catalog(
    repo: &Path,
    id: &str,
    dry_run: bool,
) -> DaloResult<TeamManifestMutationReport> {
    mutate_team_manifest(
        repo,
        TeamManifestAction::CatalogRemoved,
        Some(id),
        dry_run,
        |manifest| {
            let before = manifest.catalogs.len();
            manifest.catalogs.retain(|catalog| catalog.id != id);
            if manifest.catalogs.len() == before {
                return Err(manifest_catalog_not_found(id, &manifest.catalogs));
            }
            Ok(())
        },
    )
}

fn mutate_team_manifest(
    repo: &Path,
    action: TeamManifestAction,
    catalog_id: Option<&str>,
    dry_run: bool,
    mutation: impl FnOnce(&mut TeamManifest) -> DaloResult<()>,
) -> DaloResult<TeamManifestMutationReport> {
    mutate_team_manifest_checked(repo, action, catalog_id, dry_run, mutation, |_, _| {
        Ok(Vec::new())
    })
}

/// Apply a manifest mutation, then run `check` on the result before writing.
///
/// `check` returns warnings for the report; an error leaves the file untouched.
fn mutate_team_manifest_checked(
    repo: &Path,
    action: TeamManifestAction,
    catalog_id: Option<&str>,
    dry_run: bool,
    mutation: impl FnOnce(&mut TeamManifest) -> DaloResult<()>,
    check: impl FnOnce(&Path, &TeamManifest) -> DaloResult<Vec<String>>,
) -> DaloResult<TeamManifestMutationReport> {
    let path = team_manifest_path(repo)?;
    reject_symlinked_manifest(&path)?;
    let mut manifest = read_managed_manifest(&path)?;
    mutation(&mut manifest)?;
    validate_managed_manifest(&path, &manifest)?;
    let warnings = check(&path, &manifest)?;
    if !dry_run {
        write_manifest_atomic(&path, &manifest)?;
    }
    Ok(TeamManifestMutationReport {
        path,
        action,
        catalog_id: catalog_id.map(str::to_owned),
        dry_run,
        warnings,
        manifest,
    })
}

/// Resolve one catalog's skill selectors against its declared version.
///
/// The check is advisory: authoring commands keep their exit status, write the
/// declaration, and return warnings. A selector that matches no skill, or more
/// than one, is reported with the known skills, because a teammate's sync would
/// skip the catalog. A tracking declaration is checked with the same branch
/// fetch members use, so a tag of the same name does not pass for a branch.
/// When the upstream cannot be read (offline, missing ref), a warning says the
/// selectors were not verified.
fn verify_catalog_selectors(
    manifest_path: &Path,
    manifest: &TeamManifest,
    catalog_id: &str,
) -> DaloResult<Vec<String>> {
    let Some(declaration) = manifest
        .catalogs
        .iter()
        .find(|catalog| catalog.id == catalog_id)
    else {
        return Ok(Vec::new());
    };
    if declaration.skills.is_empty() {
        return Ok(Vec::new());
    }
    let team_id = manifest
        .source
        .as_ref()
        .and_then(|source| source.id.as_deref())
        .expect("managed manifest validation requires a source id");
    let source_id = derived_source_id(team_id, catalog_id);
    let manifest_root = manifest_path
        .parent()
        .expect("team manifest path has a parent");
    let location = source::resolve_source_location(&declaration.url, manifest_root);
    let scope = declaration.path.as_deref();
    let tracking = declaration.update_policy == CatalogUpdatePolicy::Track;
    let temp = tempfile::tempdir()?;
    let checkout = temp.path().join("checkout");
    let scanned = (|| -> DaloResult<(String, Vec<SkillRecord>)> {
        git::clone_repo_with_scope(&location, &checkout, scope)?;
        let commit = if tracking {
            git::fetch_tracking_branch(&checkout, &declaration.version)?
        } else {
            git::resolve_manifest_revision(&checkout, &declaration.version)?
        };
        git::checkout_detached(&checkout, &commit)?;
        if let Some(path) = scope {
            git::resolve_project_skill_scope(&checkout, Some(path))?;
        }
        Ok((commit, scan_team_catalog(&source_id, &checkout)?.skills))
    })();
    let revision = if tracking {
        format!("branch `{}`", declaration.version)
    } else {
        format!("`{}`", declaration.version)
    };
    let (commit, skills) = match scanned {
        Ok(scanned) => scanned,
        Err(error) => {
            return Ok(vec![format!(
                "skill selectors for catalog `{catalog_id}` were not verified against {revision}: {error}; a teammate's `dalo sync` skips the catalog if a selector matches no skill"
            )]);
        }
    };
    match apply_skill_filters(&source_id, &checkout, &skills, &declaration.skills, scope) {
        Ok(_) => Ok(Vec::new()),
        Err(error) => Ok(vec![format!(
            "catalog `{catalog_id}` skill selectors do not resolve at {revision} ({}): {error}; the change was written, but a teammate's `dalo sync` skips this catalog until the selectors match; fix them with `dalo team catalog skills {catalog_id} <filter>...`",
            short_commit(&commit)
        )]),
    }
}

fn team_manifest_path(repo: &Path) -> DaloResult<PathBuf> {
    let repo = fs::canonicalize(repo).map_err(|error| DaloError::InvalidStorePath {
        path: repo.to_path_buf(),
        reason: match error.kind() {
            std::io::ErrorKind::NotFound => "team repository was not found".to_owned(),
            std::io::ErrorKind::PermissionDenied => {
                "team repository could not be accessed; check permissions".to_owned()
            }
            _ => "team repository could not be resolved".to_owned(),
        },
    })?;
    if !repo.is_dir() {
        return Err(DaloError::InvalidStorePath {
            path: repo,
            reason: "team repository must be a directory".to_owned(),
        });
    }
    Ok(repo.join(TEAM_MANIFEST_FILE))
}

fn read_managed_manifest(path: &Path) -> DaloResult<TeamManifest> {
    let manifest = read_manifest(path)?.ok_or_else(|| DaloError::StateError {
        reason: format!(
            "team manifest `{}` does not exist; run `dalo team init <source-id>` first",
            path.display()
        ),
    })?;
    validate_managed_manifest(path, &manifest)?;
    Ok(manifest)
}

fn validate_managed_manifest(path: &Path, manifest: &TeamManifest) -> DaloResult<()> {
    let source_id = manifest
        .source
        .as_ref()
        .and_then(|source| source.id.as_deref())
        .ok_or_else(|| DaloError::FileParse {
            path: path.to_path_buf(),
            reason: "managed team manifests require `[source].id`".to_owned(),
        })?;
    validate_manifest(source_id, path, manifest)
}

fn manifest_catalog_mut<'a>(
    manifest: &'a mut TeamManifest,
    id: &str,
) -> DaloResult<&'a mut ManifestCatalog> {
    let known = manifest.catalogs.clone();
    manifest
        .catalogs
        .iter_mut()
        .find(|catalog| catalog.id == id)
        .ok_or_else(|| manifest_catalog_not_found(id, &known))
}

fn manifest_catalog_not_found(id: &str, catalogs: &[ManifestCatalog]) -> DaloError {
    DaloError::unknown_source(
        id,
        catalogs.iter().map(|catalog| catalog.id.clone()).collect(),
    )
}

fn deduplicate_filters(filters: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    filters
        .iter()
        .filter(|filter| seen.insert((*filter).clone()))
        .cloned()
        .collect()
}

fn reject_symlinked_manifest(path: &Path) -> DaloResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(DaloError::StateError {
            reason: format!(
                "team manifest `{}` is a symlink; edit its real file explicitly",
                path.display()
            ),
        });
    }
    Ok(())
}

fn write_manifest_atomic(path: &Path, manifest: &TeamManifest) -> DaloResult<()> {
    reject_symlinked_manifest(path)?;
    let parent = path.parent().ok_or_else(|| DaloError::InvalidStorePath {
        path: path.to_path_buf(),
        reason: "team manifest has no parent directory".to_owned(),
    })?;
    let content = toml::to_string_pretty(manifest)?;
    let permissions = fs::metadata(path)
        .map(|metadata| metadata.permissions())
        .unwrap_or_else(|_| fs::Permissions::from_mode(0o644));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.as_file().set_permissions(permissions)?;
    temp.write_all(content.as_bytes())?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

/// Build the manifest-derived config view that a dry-run can inspect without
/// fetching or changing store state.
///
/// A new catalog or version needs Git I/O and therefore cannot be represented
/// honestly by `sync --dry-run`; that case fails with an actionable message
/// instead of silently omitting the team declaration.
pub fn preview_team_manifests(paths: &StorePaths) -> DaloResult<UserConfig> {
    preview_team_manifests_with_degraded(paths).map(|(config, _)| config)
}

/// Preview manifest-derived sources and report catalogs a real sync would skip.
///
/// A catalog whose declared selectors do not resolve keeps its current source
/// entry in the preview, exactly as a real sync keeps it.
pub fn preview_team_manifests_with_degraded(
    paths: &StorePaths,
) -> DaloResult<(UserConfig, Vec<DegradedTeamCatalog>)> {
    let mut config = store::read_config(paths)?;
    let mut degraded = Vec::new();
    let lock = catalog::read_source_lock(paths)?;
    let team_sources = config
        .sources
        .iter()
        .filter(|candidate| {
            candidate.enabled && candidate.kind == SourceKind::Team && candidate.subpath.is_none()
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut expected = BTreeSet::new();

    for team in &team_sources {
        let manifest_path = team.path.join(TEAM_MANIFEST_FILE);
        let Some(manifest) = read_manifest(&manifest_path)? else {
            continue;
        };
        validate_manifest(&team.id, &manifest_path, &manifest)?;
        for declaration in &manifest.catalogs {
            let source_id = derived_source_id(&team.id, &declaration.id);
            expected.insert(source_id.clone());
            let location = source::resolve_source_location(&declaration.url, &team.path);
            let existing = preview_derived_source(&config, team, declaration, &source_id)?;
            if existing.declared_by.as_deref() != Some(team.id.as_str()) {
                return Err(derived_source_conflict(
                    &config,
                    &existing,
                    team,
                    declaration,
                    &source_id,
                ));
            }
            if existing.url.as_deref() != Some(location.as_str()) {
                return Err(dry_run_requires_sync(&source_id, "catalog URL changed"));
            }
            if existing.declared_ref.as_deref() != Some(declaration.version.as_str()) {
                return Err(dry_run_requires_sync(&source_id, "catalog version changed"));
            }
            let locked = lock
                .catalog(&source_id)
                .ok_or_else(|| dry_run_requires_sync(&source_id, "catalog pin is missing"))?;
            if git::rev_parse_head(&existing.path)? != locked.commit {
                return Err(dry_run_requires_sync(
                    &source_id,
                    "catalog checkout does not match its pin",
                ));
            }
            let scanned = scan_team_catalog(&source_id, &existing.path)?;
            let selection = match apply_skill_filters(
                &source_id,
                &existing.path,
                &scanned.skills,
                &declaration.skills,
                declaration.path.as_deref(),
            ) {
                Ok(selection) => selection,
                Err(error) => {
                    degraded.push(DegradedTeamCatalog::new(
                        team,
                        declaration,
                        &source_id,
                        existing.path.clone(),
                        true,
                        &error,
                    ));
                    continue;
                }
            };
            let mut preview = existing;
            preview.branch = (declaration.update_policy == CatalogUpdatePolicy::Track)
                .then(|| declaration.version.clone());
            preview.update_policy = Some(
                if declaration.update_policy == CatalogUpdatePolicy::Track {
                    "manifest-track"
                } else {
                    "manifest"
                }
                .to_owned(),
            );
            preview.priority = declaration.priority.unwrap_or(team.priority + 1);
            preview.namespace = declaration.namespace.clone();
            preview.selection = selection;
            upsert_derived_source(&mut config, preview, team, declaration)?;
        }
    }
    config
        .sources
        .retain(|candidate| candidate.declared_by.is_none() || expected.contains(&candidate.id));
    source::sort_sources(&mut config.sources);
    Ok((config, degraded))
}

/// Team catalog declared by an enabled team source but absent from config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnsyncedTeamCatalog {
    /// Namespaced source ID the catalog will use once synced.
    pub source_id: String,
    /// Team source that declares the catalog.
    pub team_id: String,
    /// Catalog ID local to the team manifest.
    pub catalog_id: String,
}

/// Read-only team catalog selection health for `status` and `doctor`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TeamCatalogSelectionHealth {
    /// Synced catalogs whose current declaration selects skills their
    /// checkout does not provide; sync skips them and keeps the old selection.
    pub degraded: Vec<DegradedTeamCatalog>,
    /// Declared catalogs that no sync has added yet.
    pub unsynced: Vec<UnsyncedTeamCatalog>,
}

/// Check every enabled team manifest against configured catalogs without
/// touching Git state.
///
/// A declaration the last real sync skipped is reported from the store's
/// failure record while the declaration is unchanged, because the retained
/// checkout may still satisfy the old selection (a tracked branch that renamed
/// a skill, for example). Otherwise selectors are resolved against the local
/// checkout, only for catalogs whose configured version matches the
/// declaration, because only then is that checkout the declared content;
/// version drift is reported by the provenance check instead. Unreadable or
/// invalid manifests are skipped here and reported elsewhere.
pub fn team_catalog_selection_health(
    paths: &StorePaths,
    config: &UserConfig,
) -> TeamCatalogSelectionHealth {
    let mut health = TeamCatalogSelectionHealth::default();
    let recorded = read_team_catalog_failures(paths);
    for team in config.sources.iter().filter(|candidate| {
        candidate.enabled && candidate.kind == SourceKind::Team && candidate.subpath.is_none()
    }) {
        let manifest_path = team.path.join(TEAM_MANIFEST_FILE);
        let Ok(Some(manifest)) = read_manifest(&manifest_path) else {
            continue;
        };
        if validate_manifest(&team.id, &manifest_path, &manifest).is_err() {
            continue;
        }
        for declaration in &manifest.catalogs {
            let source_id = derived_source_id(&team.id, &declaration.id);
            let source = config.sources.iter().find(|candidate| {
                candidate.declared_by.as_deref() == Some(team.id.as_str())
                    && source_matches_owned_declaration(candidate, &declaration.id)
            });
            if let Some(failure) = recorded.iter().find(|failure| {
                failure.source_id == source_id
                    && failure.team_id == team.id
                    && failure.catalog_id == declaration.id
                    && failure.version == declaration.version
                    && failure.skills == declaration.skills
            }) {
                health.degraded.push(DegradedTeamCatalog {
                    source_id: failure.source_id.clone(),
                    team_id: failure.team_id.clone(),
                    catalog_id: failure.catalog_id.clone(),
                    path: source.map_or_else(
                        || paths.sources_dir.join(&source_id).join("checkout"),
                        |source| source.path.clone(),
                    ),
                    configured: source.is_some(),
                    reason: failure.reason.clone(),
                });
                continue;
            }
            let Some(source) = source else {
                health.unsynced.push(UnsyncedTeamCatalog {
                    source_id,
                    team_id: team.id.clone(),
                    catalog_id: declaration.id.clone(),
                });
                continue;
            };
            if source.declared_ref.as_deref() != Some(declaration.version.as_str()) {
                continue;
            }
            let Ok(inventory) = scan_team_catalog(&source.id, &source.path) else {
                continue;
            };
            if let Err(error) = apply_skill_filters(
                &source.id,
                &source.path,
                &inventory.skills,
                &declaration.skills,
                declaration.path.as_deref(),
            ) {
                health.degraded.push(DegradedTeamCatalog::new(
                    team,
                    declaration,
                    &source.id,
                    source.path.clone(),
                    true,
                    &error,
                ));
            }
        }
    }
    health
}

fn dry_run_requires_sync(source_id: &str, reason: &str) -> DaloError {
    DaloError::StateError {
        reason: format!(
            "cannot preview team catalog `{source_id}` without changing Git state ({reason}); run `dalo sync` to reconcile it first"
        ),
    }
}

fn preview_derived_source(
    config: &UserConfig,
    team: &SourceConfig,
    declaration: &ManifestCatalog,
    source_id: &str,
) -> DaloResult<SourceConfig> {
    if let Some(existing) = config
        .sources
        .iter()
        .find(|candidate| candidate.id == source_id)
    {
        if let Some(scope) = declaration.path.as_deref() {
            if !git::scoped_catalog_checkout_matches(&existing.path, &declaration.version, scope)? {
                return Err(dry_run_requires_sync(
                    source_id,
                    "scoped checkout needs acquisition",
                ));
            }
        } else if git::scoped_catalog_checkout_path(&existing.path)?.is_some() {
            return Err(dry_run_requires_sync(
                source_id,
                "scoped `path` was removed",
            ));
        }
        return Ok(existing.clone());
    }
    if let Some(legacy) = config.sources.iter().find(|candidate| {
        candidate.declared_by.as_deref() == Some(team.id.as_str())
            && source_matches_owned_declaration(candidate, &declaration.id)
    }) {
        return Err(dry_run_requires_sync(
            source_id,
            &format!(
                "derived source id requires migration from legacy `{}`",
                legacy.id
            ),
        ));
    }
    Err(dry_run_requires_sync(
        source_id,
        "catalog is not cloned yet",
    ))
}

/// Reconcile every enabled team source's `dalo.toml` into local managed state.
///
/// The team checkout remains the authority for URL, revision, priority, and
/// skill selection. Approvals remain local and are never granted here.
pub fn reconcile_team_manifests(
    paths: &StorePaths,
) -> DaloResult<(ManifestReconcileReport, ManifestRollback)> {
    let original_config = store::read_config(paths)?;
    let original_lock = catalog::read_source_lock(paths)?;
    let original_approvals = store::read_approvals(paths)?;
    let mut config = original_config.clone();
    let mut lock = original_lock.clone();
    let mut approvals = original_approvals.clone();
    let team_sources = original_config
        .sources
        .iter()
        .filter(|candidate| {
            candidate.enabled && candidate.kind == SourceKind::Team && candidate.subpath.is_none()
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut expected = BTreeSet::new();
    let mut configured = Vec::new();
    let mut catalogs = Vec::new();
    let mut checkout_commits = Vec::new();
    let mut replaced_checkouts = Vec::new();
    let mut created_paths = Vec::new();
    let mut degraded = Vec::new();

    // Validate all declarations before any catalog checkout can move. A later
    // team's malformed manifest must not strand an earlier tracking update.
    let mut manifests = Vec::new();
    let mut seen_derived_folded: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for team in &team_sources {
        let manifest_path = team.path.join(TEAM_MANIFEST_FILE);
        if let Some(manifest) = read_manifest(&manifest_path)? {
            validate_manifest(&team.id, &manifest_path, &manifest)?;
            for declaration in &manifest.catalogs {
                let source_id = derived_source_id(&team.id, &declaration.id);
                let folded = source_id.to_ascii_lowercase();
                if let Some(previous) = seen_derived_folded.insert(folded, source_id.clone()) {
                    return Err(DaloError::StateError {
                        reason: format!(
                            "team catalog `{source_id}` collides case-insensitively with `{previous}`"
                        ),
                    });
                }
                if let Some(existing) = config
                    .sources
                    .iter()
                    .find(|candidate| candidate.id.eq_ignore_ascii_case(&source_id))
                    && (existing.id != source_id
                        || existing.declared_by.as_deref() != Some(team.id.as_str()))
                {
                    return Err(derived_source_conflict(
                        &config,
                        existing,
                        team,
                        declaration,
                        &source_id,
                    ));
                }
                ensure_no_unmanaged_checkout_content(&managed_catalog_checkout(
                    paths, &source_id,
                )?)?;
            }
            manifests.push((team, manifest));
        }
    }
    for (team, manifest) in manifests {
        for declaration in &manifest.catalogs {
            let source_id = derived_source_id(&team.id, &declaration.id);
            migrate_legacy_derived_state(
                team,
                declaration,
                &source_id,
                &config,
                &mut lock,
                &mut approvals,
            );
            expected.insert(source_id.clone());
            // Record the outermost directory this pass creates, so a failure
            // removes exactly that and never content that was already there.
            let created_path = created_checkout_path(paths, &source_id)?;
            let previous_path = config
                .sources
                .iter()
                .find(|candidate| candidate.id == source_id)
                .map(|candidate| candidate.path.clone());
            // A pending legacy-ID migration has no derived source to keep yet;
            // skipping it would remove the legacy one, so fail closed instead.
            let legacy_migration_pending = config.sources.iter().any(|candidate| {
                candidate.id != source_id
                    && candidate.declared_by.as_deref() == Some(team.id.as_str())
                    && source_matches_owned_declaration(candidate, &declaration.id)
            });
            let reconciled =
                match reconcile_catalog(paths, team, declaration, &source_id, &config, &mut lock) {
                    Ok(CatalogReconcile::Reconciled(reconciled)) => *reconciled,
                    Ok(CatalogReconcile::SelectionFailed(error)) if !legacy_migration_pending => {
                        // Only this catalog is skipped. A previous checkout,
                        // pin, and source entry stay exactly as they were.
                        remove_created_paths(created_path.as_slice());
                        degraded.push((
                            DegradedTeamCatalog::new(
                                team,
                                declaration,
                                &source_id,
                                previous_path.clone().unwrap_or_else(|| {
                                    paths.sources_dir.join(&source_id).join("checkout")
                                }),
                                previous_path.is_some(),
                                &error,
                            ),
                            declaration.clone(),
                        ));
                        continue;
                    }
                    Ok(CatalogReconcile::SelectionFailed(error)) | Err(error) => {
                        rollback_checkouts(&checkout_commits);
                        rollback_replaced_checkouts(&replaced_checkouts);
                        remove_created_paths(&created_paths);
                        remove_created_paths(created_path.as_slice());
                        return Err(error);
                    }
                };
            if let Some(previous) = reconciled.previous_commit {
                checkout_commits.push((reconciled.source.path.clone(), previous));
            }
            if let Some(replacement) = reconciled.replaced_checkout {
                replaced_checkouts.push(replacement);
            }
            if reconciled.new_checkout {
                created_paths.extend(created_path);
            }
            if let Err(error) =
                upsert_derived_source(&mut config, reconciled.source.clone(), team, declaration)
            {
                rollback_checkouts(&checkout_commits);
                rollback_replaced_checkouts(&replaced_checkouts);
                remove_created_paths(&created_paths);
                return Err(error);
            }
            catalogs.push(reconciled.report);
            configured.push(reconciled.source.id);
        }
    }

    let removed = config
        .sources
        .iter()
        .filter(|candidate| candidate.declared_by.is_some() && !expected.contains(&candidate.id))
        .map(|candidate| candidate.id.clone())
        .collect::<Vec<_>>();
    if !removed.is_empty() {
        let removed_set = removed.iter().cloned().collect::<BTreeSet<_>>();
        config
            .sources
            .retain(|candidate| !removed_set.contains(&candidate.id));
        lock.catalogs
            .retain(|candidate| !removed_set.contains(&candidate.source_id));
        approvals.approvals.retain(|approval| {
            !removed_set.iter().any(|source_id| {
                approval.value == *source_id || approval.value.starts_with(&format!("{source_id}:"))
            })
        });
    }

    source::sort_sources(&mut config.sources);
    configured.sort();
    configured.dedup();
    // Keep the last failed declaration visible to `doctor` and `status`: a
    // retained checkout still resolves its old selection, so only this record
    // remembers why the declared one was skipped.
    let persisted = write_team_catalog_failures(paths, &degraded).and_then(|()| {
        persist_reconciled_state(
            paths,
            &original_config,
            &original_lock,
            &original_approvals,
            &config,
            &lock,
            &approvals,
        )
    });
    if let Err(error) = persisted {
        rollback_checkouts(&checkout_commits);
        rollback_replaced_checkouts(&replaced_checkouts);
        remove_created_paths(&created_paths);
        return Err(error);
    }

    Ok((
        ManifestReconcileReport {
            configured,
            removed,
            catalogs,
            degraded: degraded.into_iter().map(|(catalog, _)| catalog).collect(),
        },
        ManifestRollback {
            original_config,
            original_lock,
            original_approvals,
            checkout_commits,
            replaced_checkouts,
            created_paths,
        },
    ))
}

/// Refuse a managed checkout path that holds content without a Git checkout.
///
/// Dalo only ever creates that path by cloning into it, so anything else was
/// put there by someone else. Sync neither clones over it nor removes it.
fn ensure_no_unmanaged_checkout_content(checkout: &Path) -> DaloResult<()> {
    if fs::symlink_metadata(checkout).is_ok()
        && fs::symlink_metadata(checkout.join(".git")).is_err()
    {
        return Err(DaloError::SourceCheckoutExists {
            path: checkout.to_path_buf(),
            reason: "it is not a Git checkout Dalo created, so sync leaves it untouched; move it aside, then run `dalo sync`".to_owned(),
        });
    }
    Ok(())
}

/// The outermost directory a new checkout for `source_id` would create.
///
/// `None` when the checkout already exists. When `sources/<id>/` already
/// exists, only its `checkout/` is new, so anything else in it is preserved.
fn created_checkout_path(paths: &StorePaths, source_id: &str) -> DaloResult<Option<PathBuf>> {
    let source_dir = paths.sources_dir.join(source_id);
    let checkout = managed_catalog_checkout(paths, source_id)?;
    Ok(if fs::symlink_metadata(&source_dir).is_err() {
        Some(source_dir)
    } else if fs::symlink_metadata(&checkout).is_err() {
        Some(checkout)
    } else {
        None
    })
}

/// Best-effort removal of directories this reconciliation created.
fn remove_created_paths(created: &[PathBuf]) {
    for path in created {
        let _ = fs::remove_dir_all(path);
    }
}

fn rollback_checkouts(checkouts: &[(PathBuf, String)]) {
    for (checkout, commit) in checkouts.iter().rev() {
        let _ = git::checkout_detached(checkout, commit);
    }
}

#[derive(Debug, Clone)]
struct CheckoutReplacement {
    checkout: PathBuf,
    backup_dir: PathBuf,
}

impl CheckoutReplacement {
    fn rollback(&self) -> DaloResult<()> {
        let replacement = self.backup_dir.join("replacement");
        fs::rename(&self.checkout, &replacement)?;
        if let Err(error) = fs::rename(self.backup_dir.join("checkout"), &self.checkout) {
            let _ = fs::rename(&replacement, &self.checkout);
            return Err(error.into());
        }
        fs::remove_dir_all(&self.backup_dir)?;
        Ok(())
    }
}

fn rollback_replaced_checkouts(replacements: &[CheckoutReplacement]) {
    for replacement in replacements.iter().rev() {
        let _ = replacement.rollback();
    }
}

fn cleanup_replaced_checkouts(replacements: &[CheckoutReplacement]) {
    for replacement in replacements {
        let _ = fs::remove_dir_all(&replacement.backup_dir);
    }
}

/// Read one bounded team manifest without mutating source or store state.
pub fn read_manifest(path: &Path) -> DaloResult<Option<TeamManifest>> {
    if !path.exists() {
        return Ok(None);
    }
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > MAX_MANIFEST_BYTES {
        return Err(DaloError::StateError {
            reason: format!(
                "team manifest `{}` exceeds the {MAX_MANIFEST_BYTES}-byte safety limit",
                path.display()
            ),
        });
    }
    let mut content = String::new();
    file.take(MAX_MANIFEST_BYTES).read_to_string(&mut content)?;
    #[derive(Deserialize)]
    struct SchemaVersionProbe {
        #[serde(default = "default_schema_version")]
        schema_version: u32,
    }
    let probe =
        toml::from_str::<SchemaVersionProbe>(&content).map_err(|error| DaloError::FileParse {
            path: path.to_path_buf(),
            reason: error.to_string(),
        })?;
    if !matches!(
        probe.schema_version,
        TEAM_MANIFEST_SCHEMA_VERSION
            | SCOPED_CATALOG_SCHEMA_VERSION
            | TRACKING_CATALOG_SCHEMA_VERSION
    ) {
        return Err(DaloError::UnsupportedSchema {
            path: path.to_path_buf(),
            version: probe.schema_version,
            supported: TRACKING_CATALOG_SCHEMA_VERSION,
        });
    }
    toml::from_str(&content)
        .map(Some)
        .map_err(|error| DaloError::FileParse {
            path: path.to_path_buf(),
            reason: error.to_string(),
        })
}

fn validate_manifest(team_id: &str, path: &Path, manifest: &TeamManifest) -> DaloResult<()> {
    if !matches!(
        manifest.schema_version,
        TEAM_MANIFEST_SCHEMA_VERSION
            | SCOPED_CATALOG_SCHEMA_VERSION
            | TRACKING_CATALOG_SCHEMA_VERSION
    ) {
        return Err(DaloError::UnsupportedSchema {
            path: path.to_path_buf(),
            version: manifest.schema_version,
            supported: TRACKING_CATALOG_SCHEMA_VERSION,
        });
    }
    if let Some(source) = &manifest.source
        && let Some(id) = &source.id
        && id != team_id
    {
        return Err(DaloError::StateError {
            reason: format!(
                "team manifest `{}` declares source id `{id}`, but it was added as `{team_id}`",
                path.display()
            ),
        });
    }
    if let Some(selection) = &manifest.selection {
        let declared_id = manifest
            .source
            .as_ref()
            .and_then(|source| source.id.as_deref());
        if declared_id != Some(team_id) {
            return Err(DaloError::FileParse {
                path: path.to_path_buf(),
                reason: format!(
                    "[source].id must equal configured source `{team_id}` when [selection] is present"
                ),
            });
        }
        let mut seen = BTreeSet::new();
        for selected in &selection.plugins {
            if !valid_qualified_plugin_ref(&selected.reference)
                || !seen.insert(selected.reference.as_str())
            {
                return Err(DaloError::FileParse {
                    path: path.to_path_buf(),
                    reason: format!(
                        "invalid or duplicate plugin selection `{}`",
                        selected.reference
                    ),
                });
            }
        }
    }
    let mut ids: std::collections::BTreeMap<String, &str> = std::collections::BTreeMap::new();
    for catalog in &manifest.catalogs {
        if !source::is_valid_source_id(&catalog.id) {
            return Err(DaloError::InvalidSourceId {
                id: catalog.id.clone(),
                reason: "team catalog ids must match `[A-Za-z0-9._-]+`".to_owned(),
            });
        }
        let folded = catalog.id.to_ascii_lowercase();
        if let Some(existing) = ids.insert(folded, catalog.id.as_str()) {
            let reason = if existing == catalog.id {
                format!(
                    "team manifest `{}` declares catalog `{}` more than once",
                    path.display(),
                    catalog.id
                )
            } else {
                format!(
                    "team manifest `{}` declares catalog `{}` which collides case-insensitively with `{existing}`",
                    path.display(),
                    catalog.id
                )
            };
            return Err(DaloError::StateError { reason });
        }
        git::validate_remote_url(&catalog.url)?;
        if git::validate_manifest_revision(&catalog.version).is_err() {
            return Err(DaloError::StateError {
                reason: format!(
                    "team catalog `{}` has an invalid version `{}`; expected a Git commit, tag, or ref",
                    catalog.id, catalog.version
                ),
            });
        }
        if catalog.update_policy == CatalogUpdatePolicy::Track {
            if manifest.schema_version < TRACKING_CATALOG_SCHEMA_VERSION {
                return Err(DaloError::FileParse {
                    path: path.to_path_buf(),
                    reason: format!(
                        "team catalog `{}` needs schema_version = 3 for branch tracking",
                        catalog.id
                    ),
                });
            }
            git::validate_tracking_branch(&catalog.version)?;
            if catalog.path.is_some() {
                return Err(DaloError::StateError {
                    reason: format!(
                        "team catalog `{}` cannot combine branch tracking with a scoped `path`; use an exact commit for shallow scoped checkouts",
                        catalog.id
                    ),
                });
            }
        }
        validate_filters(&catalog.skills)?;
        if let Some(scope) = &catalog.path {
            if manifest.schema_version < SCOPED_CATALOG_SCHEMA_VERSION {
                return Err(DaloError::FileParse {
                    path: path.to_path_buf(),
                    reason: format!(
                        "team catalog `{}` needs schema_version = {} for `path`",
                        catalog.id, SCOPED_CATALOG_SCHEMA_VERSION
                    ),
                });
            }
            if git::validate_project_skill_path(scope)?.is_none() {
                return Err(DaloError::FileParse {
                    path: path.to_path_buf(),
                    reason: format!(
                        "team catalog `{}` path must name a repository subdirectory",
                        catalog.id
                    ),
                });
            }
            git::validate_full_pinned_commit(&catalog.version)?;
        }
        source::validate_source_namespace(catalog.namespace.as_deref())?;
    }
    Ok(())
}

fn valid_qualified_plugin_ref(reference: &str) -> bool {
    let mut parts = reference.split(':');
    let (Some(source), Some(selector), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !source.is_empty()
        && !selector.is_empty()
        && !source.contains(['#', '/', '\\'])
        && !selector.contains(['#', '/', '\\'])
}

fn validate_filters(filters: &[String]) -> DaloResult<()> {
    for filter in filters {
        let reference = filter
            .strip_prefix('+')
            .or_else(|| filter.strip_prefix('-'))
            .unwrap_or(filter);
        if reference.is_empty() {
            return Err(DaloError::StateError {
                reason: "team manifest skill filters must name a skill after `+` or `-`".to_owned(),
            });
        }
    }
    Ok(())
}

pub(crate) fn derived_source_id(team_id: &str, catalog_id: &str) -> String {
    // Preserve the original readable form for ordinary IDs. If either
    // component contains the legacy separator, encode both into a point-free
    // alphabet whose fixed delimiter cannot occur in the hex payload.
    if !team_id.contains('.') && !catalog_id.contains('.') {
        return legacy_derived_source_id(team_id, catalog_id);
    }
    format!(
        "team-{}-catalog-{}",
        encode_source_id_component(team_id),
        encode_source_id_component(catalog_id)
    )
}

fn legacy_derived_source_id(team_id: &str, catalog_id: &str) -> String {
    format!("{team_id}.{catalog_id}")
}

fn encode_source_id_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(value.len() * 2);
    for byte in value.bytes() {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// Match a catalog declaration only after its owning team is known from
/// persisted `declared_by` metadata. The legacy ID is ambiguous across teams,
/// so this helper must never be used to discover ownership.
pub(crate) fn source_matches_owned_declaration(source: &SourceConfig, catalog_id: &str) -> bool {
    source.declared_by.as_deref().is_some_and(|team_id| {
        source.id == derived_source_id(team_id, catalog_id)
            || source.id == legacy_derived_source_id(team_id, catalog_id)
    })
}

fn migrate_legacy_derived_state(
    team: &SourceConfig,
    declaration: &ManifestCatalog,
    source_id: &str,
    config: &UserConfig,
    lock: &mut catalog::SourceLock,
    approvals: &mut store::ApprovalsFile,
) {
    let legacy_id = legacy_derived_source_id(&team.id, &declaration.id);
    if legacy_id == source_id
        || !config.sources.iter().any(|source| {
            source.id == legacy_id && source.declared_by.as_deref() == Some(team.id.as_str())
        })
    {
        return;
    }

    if lock.catalog(source_id).is_none() {
        if let Some(legacy) = lock
            .catalogs
            .iter_mut()
            .find(|entry| entry.source_id == legacy_id)
        {
            legacy.source_id = source_id.to_owned();
        }
    } else {
        lock.catalogs.retain(|entry| entry.source_id != legacy_id);
    }

    let legacy_prefix = format!("{legacy_id}:");
    for approval in &mut approvals.approvals {
        if approval.scope == "source" && approval.value == legacy_id {
            approval.value = source_id.to_owned();
        } else if let Some(suffix) = approval.value.strip_prefix(&legacy_prefix) {
            approval.value = format!("{source_id}:{suffix}");
        }
    }
    let mut seen = BTreeSet::new();
    approvals
        .approvals
        .retain(|approval| seen.insert((approval.scope.clone(), approval.value.clone())));
}

fn derived_source_conflict(
    config: &UserConfig,
    existing: &SourceConfig,
    team: &SourceConfig,
    declaration: &ManifestCatalog,
    source_id: &str,
) -> DaloError {
    let incoming_manifest = team.path.join(TEAM_MANIFEST_FILE);
    let reason = if let Some((existing_manifest, existing_catalog_id)) =
        existing_manifest_declaration(config, existing)
    {
        format!(
            "team manifest `{}` catalog `{}` derives source `{source_id}`, which conflicts with team manifest `{}` catalog `{existing_catalog_id}`; rename one catalog id and run `dalo sync`",
            incoming_manifest.display(),
            declaration.id,
            existing_manifest.display()
        )
    } else if let Some(existing_team) = existing.declared_by.as_deref() {
        format!(
            "team manifest `{}` catalog `{}` derives source `{source_id}`, which conflicts with stale state owned by team manifest `{}`; reconcile or remove the stale derived source before retrying",
            incoming_manifest.display(),
            declaration.id,
            config
                .sources
                .iter()
                .find(|source| source.id == existing_team)
                .map_or_else(
                    || PathBuf::from(existing_team),
                    |source| source.path.join(TEAM_MANIFEST_FILE)
                )
                .display()
        )
    } else {
        format!(
            "team manifest `{}` catalog `{}` derives source `{source_id}`, which conflicts with independently configured source `{}`; rename the catalog or remove the independent source before retrying",
            incoming_manifest.display(),
            declaration.id,
            existing.id
        )
    };
    DaloError::StateError { reason }
}

fn existing_manifest_declaration(
    config: &UserConfig,
    source: &SourceConfig,
) -> Option<(PathBuf, String)> {
    let team_id = source.declared_by.as_deref()?;
    let team = config.sources.iter().find(|team| team.id == team_id)?;
    let manifest_path = team.path.join(TEAM_MANIFEST_FILE);
    let manifest = read_manifest(&manifest_path).ok().flatten()?;
    let declaration = manifest
        .catalogs
        .iter()
        .find(|declaration| source_matches_owned_declaration(source, &declaration.id))?;
    Some((manifest_path, declaration.id.clone()))
}

fn consumer_declaration(
    config: &UserConfig,
    source_id: &str,
) -> DaloResult<(SourceConfig, ManifestCatalog)> {
    let existing = config.sources.iter().find(|source| source.id == source_id);
    let mut matches = Vec::new();
    for team in config.sources.iter().filter(|source| {
        source.enabled && source.kind == SourceKind::Team && source.subpath.is_none()
    }) {
        let path = team.path.join(TEAM_MANIFEST_FILE);
        let Some(manifest) = read_manifest(&path)? else {
            continue;
        };
        validate_manifest(&team.id, &path, &manifest)?;
        for declaration in manifest.catalogs {
            let owned_match = existing.is_some_and(|source| {
                source.declared_by.as_deref() == Some(team.id.as_str())
                    && source_matches_owned_declaration(source, &declaration.id)
            });
            if derived_source_id(&team.id, &declaration.id) == source_id || owned_match {
                matches.push((team.clone(), declaration));
            }
        }
    }
    let [(team, declaration)] = matches.as_slice() else {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "candidate audit requires exactly one configured team declaration for derived catalog `{source_id}`; found {}",
                matches.len()
            ),
        });
    };
    if let Some(existing) = existing {
        if existing.kind != SourceKind::Catalog
            || existing.declared_by.as_deref() != Some(team.id.as_str())
        {
            return Err(derived_source_conflict(
                config,
                existing,
                team,
                declaration,
                source_id,
            ));
        }
        let location = source::resolve_source_location(&declaration.url, &team.path);
        if existing.url.as_deref() != Some(location.as_str()) {
            return Err(DaloError::StateError {
                reason: format!(
                    "team manifest changed the URL for `{source_id}`; reconcile the declaration before candidate review"
                ),
            });
        }
    }
    Ok((team.clone(), declaration.clone()))
}

fn candidate_provenance(
    team: &SourceConfig,
    source_id: &str,
    location: &str,
    commit: &str,
    scope: Option<String>,
    selection: &[String],
) -> DaloResult<audit::CandidateProvenance> {
    git::validate_full_pinned_commit(commit)?;
    Ok(audit::CandidateProvenance {
        team_source_id: team.id.clone(),
        team_location: team
            .url
            .as_deref()
            .map(git::display_remote_url)
            .unwrap_or_else(|| {
                store::comparable_path(&team.path)
                    .to_string_lossy()
                    .into_owned()
            }),
        derived_source_id: source_id.to_owned(),
        catalog_location: git::display_remote_url(location),
        commit: commit.to_owned(),
        scope,
        selected_set_hash: audit::CandidateProvenance::selection_hash(selection)?,
    })
}

pub(crate) fn installed_audit_provenance(
    paths: &StorePaths,
    source: &SourceConfig,
) -> DaloResult<audit::CandidateProvenance> {
    let checkout = managed_catalog_checkout(paths, &source.id)?;
    let config = store::read_config(paths)?;
    let (team, _) = consumer_declaration(&config, &source.id)?;
    let lock = catalog::read_source_lock(paths)?;
    let locked = lock
        .catalog(&source.id)
        .ok_or_else(|| DaloError::StateError {
            reason: format!(
                "derived catalog `{}` has no installed source lock",
                source.id
            ),
        })?;
    if source.kind != SourceKind::Catalog
        || source.declared_by.as_deref() != Some(team.id.as_str())
        || source.selection.iter().collect::<BTreeSet<_>>()
            != locked.selected.iter().collect::<BTreeSet<_>>()
        || store::comparable_path(&source.path) != store::comparable_path(&checkout)
        || git::rev_parse_head(&source.path)? != locked.commit
    {
        return Err(DaloError::StateError {
            reason: format!(
                "derived catalog `{}` does not match its installed source lock",
                source.id
            ),
        });
    }
    if git::has_checkout_local_content(&source.path)? {
        return Err(DaloError::DirtySource {
            source_id: source.id.clone(),
            path: source.path.clone(),
        });
    }
    let scope = git::scoped_catalog_checkout_path(&source.path)?;
    if let Some(scope) = scope.as_deref()
        && !git::scoped_catalog_checkout_matches(&source.path, &locked.commit, scope)?
    {
        return Err(DaloError::StateError {
            reason: format!(
                "derived catalog `{}` has invalid scoped checkout state",
                source.id
            ),
        });
    }
    let location = source.url.as_deref().ok_or_else(|| DaloError::StateError {
        reason: format!("derived catalog `{}` has no repository location", source.id),
    })?;
    candidate_provenance(
        &team,
        &source.id,
        location,
        &locked.commit,
        scope,
        &locked.selected,
    )
}

fn managed_catalog_checkout(paths: &StorePaths, source_id: &str) -> DaloResult<PathBuf> {
    let source_dir = paths.sources_dir.join(source_id);
    let checkout = source_dir.join("checkout");
    for directory in [&source_dir, &checkout] {
        match fs::symlink_metadata(directory) {
            Ok(metadata) if !metadata.file_type().is_dir() => {
                return Err(DaloError::StateError {
                    reason: format!(
                        "derived catalog `{source_id}` has a non-directory or symlink at its managed checkout path"
                    ),
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            _ => {}
        }
    }
    Ok(checkout)
}

fn resolve_consumer_revision(
    checkout: &Path,
    declaration: &ManifestCatalog,
    existing: Option<&SourceConfig>,
    locked: Option<&CatalogLock>,
) -> DaloResult<(String, bool)> {
    if declaration.update_policy == CatalogUpdatePolicy::Track {
        return git::fetch_tracking_branch(checkout, &declaration.version)
            .map(|commit| (commit, true));
    }
    let retain_pin = existing
        .is_some_and(|source| source.declared_ref.as_deref() == Some(declaration.version.as_str()));
    let revision = if retain_pin {
        locked.map_or(declaration.version.as_str(), |entry| entry.commit.as_str())
    } else {
        git::fetch_upstream(checkout)?;
        &declaration.version
    };
    git::resolve_manifest_revision(checkout, revision).map(|commit| (commit, !retain_pin))
}

pub(crate) fn audit_consumer_candidate(
    paths: &StorePaths,
    target: &str,
    commit: &str,
    options: &AuditOptions,
) -> DaloResult<audit::CandidateAuditReport> {
    git::validate_full_pinned_commit(commit)?;
    if options
        .accept_risk
        .as_ref()
        .is_some_and(|reason| reason.trim().is_empty())
    {
        return Err(DaloError::InvalidArgument {
            reason: "risk acceptance reason must not be empty".to_owned(),
        });
    }
    let (logical_target, provider) = target
        .rsplit_once('@')
        .map_or((target, None), |(logical, provider)| {
            (logical, Some(provider))
        });
    let (source_id, selector) = logical_target
        .split_once(':')
        .filter(|(source, skill)| source::is_valid_source_id(source) && !skill.is_empty())
        .ok_or_else(|| DaloError::InvalidArgument {
            reason: "--candidate requires a derived-source:skill selector".to_owned(),
        })?;
    let config = store::read_config(paths)?;
    let (team, declaration) = consumer_declaration(&config, source_id)?;
    let existing = config.sources.iter().find(|source| source.id == source_id);
    let lock = catalog::read_source_lock(paths)?;
    let locked = lock.catalog(source_id);
    let live_checkout = managed_catalog_checkout(paths, source_id)?;
    if existing.is_some_and(|source| {
        source.subpath.is_some()
            || store::comparable_path(&source.path) != store::comparable_path(&live_checkout)
    }) {
        return Err(DaloError::StateError {
            reason: format!("derived catalog `{source_id}` does not use its managed checkout"),
        });
    }
    if live_checkout.exists() {
        if existing.is_none() || !live_checkout.join(".git").exists() {
            return Err(DaloError::StateError {
                reason: format!(
                    "derived catalog `{source_id}` has ambiguous unmanaged checkout state"
                ),
            });
        }
        if git::has_checkout_local_content(&live_checkout)? {
            return Err(DaloError::DirtySource {
                source_id: source_id.to_owned(),
                path: live_checkout,
            });
        }
        let Some(locked) = locked else {
            return Err(DaloError::StateError {
                reason: format!("derived catalog `{source_id}` has no source lock"),
            });
        };
        if git::rev_parse_head(&live_checkout)? != locked.commit {
            return Err(DaloError::StateError {
                reason: format!(
                    "derived catalog `{source_id}` checkout does not match its source lock"
                ),
            });
        }
        if declaration.path.is_none()
            && git::scoped_catalog_checkout_path(&live_checkout)?.is_some()
        {
            return Err(DaloError::StateError {
                reason: format!(
                    "derived catalog `{source_id}` removed its scoped path; reconcile before candidate review"
                ),
            });
        }
    } else if existing.is_some() || locked.is_some() {
        return Err(DaloError::StateError {
            reason: format!("derived catalog `{source_id}` is missing its managed checkout"),
        });
    }
    let location = source::resolve_source_location(&declaration.url, &team.path);
    let temporary_root = std::env::temp_dir();
    if store::comparable_path(&temporary_root).starts_with(store::comparable_path(&paths.root)) {
        return Err(DaloError::InvalidArgument {
            reason:
                "candidate reconstruction requires a temporary directory outside the consumer store"
                    .to_owned(),
        });
    }
    let temporary = tempfile::Builder::new()
        .prefix("dalo-consumer-candidate-")
        .tempdir_in(temporary_root)?;
    let checkout = temporary.path().join("checkout");
    let desired_commit = if let Some(scope) = declaration.path.as_deref() {
        if declaration.version != commit {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "candidate `{commit}` does not match declared commit `{}`",
                    declaration.version
                ),
            });
        }
        source::clone_scoped_catalog_checkout(&location, &checkout, commit, scope)?;
        declaration.version.clone()
    } else {
        source::clone_source_checkout(&location, &checkout)?;
        let (desired, _) = resolve_consumer_revision(&checkout, &declaration, existing, locked)?;
        if desired != commit {
            return Err(DaloError::InvalidArgument {
                reason: format!("candidate `{commit}` does not match sync candidate `{desired}`"),
            });
        }
        if declaration.update_policy == CatalogUpdatePolicy::Track
            && let Some(locked) = locked
            && desired != locked.commit
            && git::revision_count(&checkout, &desired, &locked.commit)? != 0
        {
            return Err(DaloError::StateError {
                reason: format!(
                    "derived catalog `{source_id}` candidate is not a fast-forward from its locked commit"
                ),
            });
        }
        git::checkout_detached(&checkout, &desired)?;
        desired
    };
    let scanned = scan_team_catalog(source_id, &checkout)?;
    let selection = apply_skill_filters(
        source_id,
        &checkout,
        &scanned.skills,
        &declaration.skills,
        declaration.path.as_deref(),
    )?;
    catalog::catalog_inventory(&checkout, &selection)?;
    let matches = scanned
        .skills
        .iter()
        .filter(|skill| skill.slot_name == selector || skill.id.as_deref() == Some(selector))
        .collect::<Vec<_>>();
    if matches.is_empty() {
        return Err(DaloError::InvalidArgument {
            reason: format!("candidate skill `{target}` is missing or ambiguous"),
        });
    }
    // A slot may have unselected alternatives; review the record sync delivers.
    let selected = matches
        .iter()
        .filter(|skill| catalog::skill_is_selected(skill, &selection, &checkout))
        .collect::<Vec<_>>();
    let skill = match selected.as_slice() {
        [skill] => **skill,
        [] => {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "candidate skill `{target}` is not selected by its team declaration"
                ),
            });
        }
        _ => {
            return Err(DaloError::InvalidArgument {
                reason: format!("candidate skill `{target}` is missing or ambiguous"),
            });
        }
    };
    let provenance = candidate_provenance(
        &team,
        source_id,
        &location,
        &desired_commit,
        declaration.path,
        &selection,
    )?;
    let (audit_ref, artifact_path) = if let Some(provider) = provider {
        audit::skill_audit_artifacts(skill).into_iter().find(|(reference, _)| reference.rsplit_once('@').is_some_and(|(_, qualifier)| qualifier == provider))
            .ok_or_else(|| DaloError::InvalidArgument { reason: format!("candidate skill `{target}` has no auditable delivery artifact for provider `{provider}`") })?
    } else {
        (skill.source_ref.clone(), skill.path.clone())
    };
    let report = audit::audit_candidate_skill(
        paths,
        &audit_ref,
        &artifact_path,
        &AuditOptions {
            exclude_root_source_metadata: store::comparable_path(&artifact_path)
                == store::comparable_path(&checkout),
            ..options.clone()
        },
        &provenance,
    )?;
    Ok(audit::CandidateAuditReport {
        report,
        candidate: provenance,
    })
}

struct ReconciledCatalog {
    source: SourceConfig,
    report: ManifestCatalogSyncReport,
    previous_commit: Option<String>,
    replaced_checkout: Option<CheckoutReplacement>,
    new_checkout: bool,
}

/// Result of reconciling one declaration that did not hit a fatal error.
enum CatalogReconcile {
    Reconciled(Box<ReconciledCatalog>),
    /// The declared skill selectors do not resolve; nothing was published.
    SelectionFailed(DaloError),
}

fn reconcile_catalog(
    paths: &StorePaths,
    team: &SourceConfig,
    declaration: &ManifestCatalog,
    source_id: &str,
    config: &UserConfig,
    lock: &mut catalog::SourceLock,
) -> DaloResult<CatalogReconcile> {
    let location = source::resolve_source_location(&declaration.url, &team.path);
    let checkout = managed_catalog_checkout(paths, source_id)?;
    let existing = config
        .sources
        .iter()
        .find(|candidate| candidate.id == source_id);
    if let Some(existing) = existing {
        if existing.declared_by.as_deref() != Some(team.id.as_str()) {
            return Err(derived_source_conflict(
                config,
                existing,
                team,
                declaration,
                source_id,
            ));
        }
        if existing.url.as_deref() != Some(location.as_str()) {
            return Err(DaloError::StateError {
                reason: format!(
                    "team manifest changed the URL for `{source_id}`; remove that catalog declaration, sync once, then add the reviewed replacement URL"
                ),
            });
        }
    }

    let new_checkout = !checkout.join(".git").exists();
    let old_commit = lock.catalog(source_id).map(|entry| entry.commit.clone());
    let tracking = declaration.update_policy == CatalogUpdatePolicy::Track;
    if tracking && !new_checkout && git::has_checkout_local_content(&checkout)? {
        return Err(DaloError::DirtySource {
            source_id: source_id.to_owned(),
            path: checkout,
        });
    }
    let mut upstream_checked = new_checkout;
    let (desired_commit, selection, inventory, previous_commit, replaced_checkout) = if let Some(
        scope,
    ) =
        declaration.path.as_deref()
    {
        upstream_checked = new_checkout
            || !git::scoped_catalog_checkout_matches(&checkout, &declaration.version, scope)?;
        let (selection, inventory, replacement) = match reconcile_scoped_catalog(
            paths,
            team,
            source_id,
            &location,
            &checkout,
            declaration,
            scope,
            new_checkout,
        )? {
            Ok(reconciled) => reconciled,
            Err(error) => return Ok(CatalogReconcile::SelectionFailed(error)),
        };
        (
            declaration.version.clone(),
            selection,
            inventory,
            None,
            replacement,
        )
    } else {
        if !new_checkout && git::scoped_catalog_checkout_path(&checkout)?.is_some() {
            return Err(DaloError::StateError {
                reason: format!(
                    "team catalog `{source_id}` removed its scoped `path`; remove the catalog declaration and sync, then add it without `path` to restore a full checkout"
                ),
            });
        }
        if new_checkout {
            source::clone_source_checkout(&location, &checkout)?;
        }
        let (desired_commit, checked) =
            resolve_consumer_revision(&checkout, declaration, existing, lock.catalog(source_id))?;
        upstream_checked |= checked;
        let current_commit = git::rev_parse_head(&checkout)?;
        if tracking && let Some(previous) = &old_commit {
            if current_commit != *previous {
                return Err(DaloError::StateError {
                    reason: format!(
                        "team catalog `{source_id}` checkout does not match its locked commit; restore {previous} before tracking updates"
                    ),
                });
            }
            if desired_commit != *previous
                && git::revision_count(&checkout, &desired_commit, previous)? != 0
            {
                return Err(DaloError::StateError {
                    reason: format!(
                        "team catalog `{source_id}` branch `{}` is not a fast-forward from {previous} to {desired_commit}; the previous pin was preserved; review the rewrite and set an explicit catalog version",
                        declaration.version
                    ),
                });
            }
        }
        let (scan_root, staging) = if current_commit == desired_commit {
            (checkout.clone(), None)
        } else {
            if git::has_checkout_local_content(&checkout)? {
                return Err(DaloError::DirtySource {
                    source_id: source_id.to_owned(),
                    path: checkout,
                });
            }
            let staging_root = paths.sources_dir.join(".manifest-staging");
            fs::create_dir_all(&staging_root)?;
            let staging = staging_root.join(format!("{source_id}-{desired_commit}"));
            if staging.exists() {
                let _ = git::remove_worktree(&checkout, &staging);
                let _ = fs::remove_dir_all(&staging);
                git::prune_worktrees(&checkout)?;
            }
            git::add_detached_worktree(&checkout, &staging, &desired_commit)?;
            (staging.clone(), Some(staging))
        };
        let candidate = scan_catalog_selection(
            paths,
            team,
            source_id,
            &scan_root,
            declaration,
            &desired_commit,
        );
        let cleanup = if let Some(staging) = &staging {
            let cleanup = git::remove_worktree(&checkout, staging);
            if let Some(staging_root) = staging.parent() {
                let _ = fs::remove_dir(staging_root);
            }
            cleanup
        } else {
            Ok(())
        };
        let (selection, inventory) = match finish_candidate_after_cleanup(candidate, cleanup)? {
            Ok(candidate) => candidate,
            Err(error) => return Ok(CatalogReconcile::SelectionFailed(error)),
        };
        if tracking && let Some(previous) = lock.catalog(source_id) {
            let drift = catalog::compare_catalog_inventory(
                &previous.inventory,
                &previous.selected,
                &inventory,
            );
            if drift
                .iter()
                .any(|entry| entry.code == DriftCode::SelectedRemoved)
            {
                return Err(DaloError::StateError {
                    reason: format!(
                        "team catalog `{source_id}` removed a previously selected skill; review the deletion and set an explicit version before advancing"
                    ),
                });
            }
        }
        let previous_commit = if current_commit == desired_commit {
            None
        } else {
            git::checkout_detached(&checkout, &desired_commit)?;
            Some(current_commit)
        };
        (desired_commit, selection, inventory, previous_commit, None)
    };
    lock.catalogs.retain(|entry| entry.source_id != source_id);
    lock.catalogs.push(CatalogLock {
        source_id: source_id.to_owned(),
        commit: desired_commit.clone(),
        selected: selection.clone(),
        inventory,
    });
    lock.catalogs
        .sort_by(|left, right| left.source_id.cmp(&right.source_id));

    Ok(CatalogReconcile::Reconciled(Box::new(ReconciledCatalog {
        report: ManifestCatalogSyncReport {
            source_id: source_id.to_owned(),
            update_policy: declaration.update_policy,
            requested_ref: declaration.version.clone(),
            old_commit,
            commit: desired_commit,
            upstream_checked,
        },
        source: SourceConfig {
            id: source_id.to_owned(),
            kind: SourceKind::Catalog,
            path: checkout,
            subpath: None,
            priority: declaration.priority.unwrap_or(team.priority + 1),
            namespace: declaration.namespace.clone(),
            enabled: true,
            trusted: false,
            url: Some(location),
            branch: tracking.then(|| declaration.version.clone()),
            update_policy: Some(
                if tracking {
                    "manifest-track"
                } else {
                    "manifest"
                }
                .to_owned(),
            ),
            selection,
            declared_by: Some(team.id.clone()),
            declared_ref: Some(declaration.version.clone()),
        },
        previous_commit,
        replaced_checkout,
        new_checkout,
    })))
}

/// Selected refs and inventory of a catalog candidate, or the selector error
/// that keeps only this catalog from being reconciled.
type CatalogSelection = Result<(Vec<String>, Vec<catalog::CatalogEntry>), DaloError>;

fn scan_catalog_selection(
    paths: &StorePaths,
    team: &SourceConfig,
    source_id: &str,
    checkout: &Path,
    declaration: &ManifestCatalog,
    commit: &str,
) -> DaloResult<CatalogSelection> {
    let scanned = scan_team_catalog(source_id, checkout)?;
    let selection = match apply_skill_filters(
        source_id,
        checkout,
        &scanned.skills,
        &declaration.skills,
        declaration.path.as_deref(),
    ) {
        Ok(selection) => selection,
        Err(error) => return Ok(Err(error)),
    };
    let location = source::resolve_source_location(&declaration.url, &team.path);
    let provenance = candidate_provenance(
        team,
        source_id,
        &location,
        commit,
        declaration.path.clone(),
        &selection,
    )?;
    audit_selected(paths, checkout, &scanned.skills, &selection, &provenance)?;
    let inventory = catalog::catalog_inventory(checkout, &selection)?;
    Ok(Ok((selection, inventory)))
}

/// A scoped catalog's selection plus the checkout it replaced, or the
/// selector error that skips only this catalog.
type ScopedCatalogSelection = Result<
    (
        Vec<String>,
        Vec<catalog::CatalogEntry>,
        Option<CheckoutReplacement>,
    ),
    DaloError,
>;

#[allow(clippy::too_many_arguments)]
fn reconcile_scoped_catalog(
    paths: &StorePaths,
    team: &SourceConfig,
    source_id: &str,
    location: &str,
    checkout: &Path,
    declaration: &ManifestCatalog,
    scope: &str,
    new_checkout: bool,
) -> DaloResult<ScopedCatalogSelection> {
    let commit = &declaration.version;
    if !new_checkout && git::scoped_catalog_checkout_matches(checkout, commit, scope)? {
        return Ok(
            scan_catalog_selection(paths, team, source_id, checkout, declaration, commit)?
                .map(|(selection, inventory)| (selection, inventory, None)),
        );
    }
    if !new_checkout && git::has_checkout_local_content(checkout)? {
        return Err(DaloError::DirtySource {
            source_id: source_id.to_owned(),
            path: checkout.to_path_buf(),
        });
    }

    let parent = checkout.parent().expect("managed checkout has a parent");
    fs::create_dir_all(parent)?;
    let staged_dir = tempfile::tempdir_in(parent)?;
    let staged = staged_dir.path().join("checkout");
    source::clone_scoped_catalog_checkout(location, &staged, commit, scope)?;
    // A selector failure drops the staged clone and leaves the old checkout.
    let (selection, inventory) =
        match scan_catalog_selection(paths, team, source_id, &staged, declaration, commit)? {
            Ok(candidate) => candidate,
            Err(error) => return Ok(Err(error)),
        };
    if new_checkout {
        fs::rename(&staged, checkout)?;
        return Ok(Ok((selection, inventory, None)));
    }

    let backup_dir = tempfile::Builder::new()
        .prefix(".checkout-backup-")
        .tempdir_in(parent)?
        .keep();
    let old = backup_dir.join("checkout");
    fs::rename(checkout, &old)?;
    if let Err(error) = fs::rename(&staged, checkout) {
        let _ = fs::rename(&old, checkout);
        return Err(error.into());
    }
    Ok(Ok((
        selection,
        inventory,
        Some(CheckoutReplacement {
            checkout: checkout.to_path_buf(),
            backup_dir,
        }),
    )))
}

/// Resolve a catalog declaration's include/exclude filters to canonical refs.
///
/// `skills` must be a catalog scan that keeps same-slot alternatives
/// ([`scan_team_catalog`]), so a path selector cannot hide a second record.
/// Path selectors may be written relative to the repository root or, when the
/// declaration sets `path`, relative to that directory. A selector that names
/// two different skills is refused as ambiguous instead of guessed, and so is a
/// selection of two paths for one slot. The returned references use the
/// direct-catalog collision rule, so each one selects exactly one record in
/// audit and delivery.
fn apply_skill_filters(
    source_id: &str,
    checkout: &Path,
    skills: &[SkillRecord],
    filters: &[String],
    scope: Option<&str>,
) -> DaloResult<Vec<String>> {
    let scope = scope.and_then(|scope| git::validate_project_skill_path(scope).ok().flatten());
    let canonical_refs = catalog::team_catalog_canonical_refs(checkout, skills);
    let candidates = skills
        .iter()
        .zip(canonical_refs)
        .map(|(skill, canonical)| {
            let relative = skill.path.strip_prefix(checkout).unwrap_or(&skill.path);
            let scoped = scope
                .as_deref()
                .and_then(|scope| relative.strip_prefix(scope).ok())
                .filter(|scoped| !scoped.as_os_str().is_empty())
                .map(Path::to_path_buf);
            let path = relative.to_string_lossy().into_owned();
            (skill, path, canonical, scoped)
        })
        .collect::<Vec<_>>();
    let has_positive = filters.iter().any(|filter| !filter.starts_with('-'));
    // Selection is tracked per record, never per name, so two records can
    // never collapse into one reference.
    let mut selected = BTreeSet::new();
    if filters.is_empty() || !has_positive {
        // "All skills" keeps one record per slot: the first in scan order,
        // exactly the record a deduplicated scan used to deliver.
        let mut slots = BTreeSet::new();
        for (index, (skill, _, _, _)) in candidates.iter().enumerate() {
            if slots.insert(skill.slot_name.as_str()) {
                selected.insert(index);
            }
        }
    }
    let mut excluded = BTreeSet::new();

    for filter in filters {
        let exclude = filter.starts_with('-');
        let reference = filter
            .strip_prefix('+')
            .or_else(|| filter.strip_prefix('-'))
            .unwrap_or(filter);
        let matches = candidates
            .iter()
            .enumerate()
            .filter(|(_, (skill, path, _, scoped))| {
                skill.slot_name == reference
                    || skill.source_ref == reference
                    || skill.id.as_deref() == Some(reference)
                    || path == reference
                    || scoped.as_deref() == Some(Path::new(reference))
            })
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [] => {
                return Err(DaloError::skill_not_found(
                    format!("{source_id}:{reference}"),
                    candidates
                        .iter()
                        .map(|(skill, path, _, _)| {
                            skill
                                .id
                                .as_ref()
                                .map_or_else(|| path.clone(), |id| format!("{id} ({path})"))
                        })
                        .collect(),
                    format!("edit {TEAM_MANIFEST_FILE} in the declaring team repository"),
                ));
            }
            [(index, _)] => {
                if exclude {
                    excluded.insert(*index);
                } else {
                    selected.insert(*index);
                }
            }
            _ => {
                return Err(DaloError::AmbiguousSkillReference {
                    reference: reference.to_owned(),
                    matches: matches
                        .iter()
                        .map(|(_, (_, path, _, _))| path.clone())
                        .collect::<Vec<_>>()
                        .join(", "),
                });
            }
        }
    }
    selected.retain(|index| !excluded.contains(index));
    let mut slots = BTreeMap::<&str, &str>::new();
    for index in &selected {
        let (skill, path, _, _) = &candidates[*index];
        if let Some(other) = slots.insert(skill.slot_name.as_str(), path.as_str()) {
            return Err(DaloError::StateError {
                reason: format!(
                    "catalog `{source_id}` cannot select multiple paths for slot `{}` (`{other}` and `{path}`); select one path and exclude the other in {TEAM_MANIFEST_FILE}",
                    skill.slot_name
                ),
            });
        }
    }
    Ok(selected
        .into_iter()
        .map(|index| candidates[index].2.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

/// Scan a team catalog checkout with every record, same-slot alternatives
/// included.
///
/// Authoring, pin review, preview, candidate audit, health checks, and member
/// reconciliation all select from this one view, so a selector that is
/// ambiguous in one of them is ambiguous in all of them.
fn scan_team_catalog(source_id: &str, checkout: &Path) -> DaloResult<inventory::SourceInventory> {
    inventory::scan_catalog_source(source_id, checkout)
}

fn finish_candidate_after_cleanup<T>(
    candidate: DaloResult<T>,
    cleanup: DaloResult<()>,
) -> DaloResult<T> {
    match candidate {
        Ok(value) => {
            cleanup?;
            Ok(value)
        }
        Err(error) => Err(error),
    }
}

fn audit_candidate_selection(
    paths: &StorePaths,
    source_id: &str,
    checkout: &Path,
    skills: &[SkillRecord],
    selection: &[String],
    accept_risk: Option<&str>,
) -> DaloResult<Vec<AuditReport>> {
    let mut reports = Vec::new();
    // Delivery matches records with `skill_is_selected`; review must audit the
    // very same records.
    for skill in skills {
        if !catalog::skill_is_selected(skill, selection, checkout) {
            continue;
        }
        let path = skill
            .path
            .strip_prefix(checkout)
            .unwrap_or(&skill.path)
            .to_path_buf();
        let mut report = audit::audit_skill(
            paths,
            &format!("{source_id}:{}", skill.slot_name),
            &skill.path,
            &AuditOptions {
                persist: false,
                accept_risk: accept_risk.map(str::to_owned),
                exclude_root_source_metadata: store::comparable_path(&skill.path)
                    == store::comparable_path(checkout),
                ..AuditOptions::default()
            },
        )?;
        report.skill_path = path;
        reports.push(report);
    }
    reports.sort_by(|left, right| left.source_ref.cmp(&right.source_ref));
    Ok(reports)
}

fn short_commit(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

fn audit_selected(
    paths: &StorePaths,
    checkout: &Path,
    skills: &[SkillRecord],
    selection: &[String],
    provenance: &audit::CandidateProvenance,
) -> DaloResult<()> {
    let mut blocked = Vec::new();
    // Audit exactly the records delivery will link: every record the
    // selection matches, same-slot alternatives included.
    for skill in skills
        .iter()
        .filter(|skill| catalog::skill_is_selected(skill, selection, checkout))
    {
        for (audit_ref, artifact_path) in audit::skill_audit_artifacts(skill) {
            let report = audit::audit_candidate_skill(
                paths,
                &audit_ref,
                &artifact_path,
                &AuditOptions {
                    exclude_root_source_metadata: store::comparable_path(&artifact_path)
                        == store::comparable_path(checkout),
                    ..AuditOptions::default()
                },
                provenance,
            )?;
            if report.is_blocking() {
                blocked.push(format!(
                    "{audit_ref} (candidate {}; inspect with {})",
                    provenance.commit,
                    store::dalo_command(
                        &paths.root,
                        &format!(
                            "audit {} --candidate {}",
                            crate::error::shell_quote_path(Path::new(&audit_ref)),
                            provenance.commit
                        )
                    )
                ));
            }
        }
    }
    if blocked.is_empty() {
        Ok(())
    } else {
        Err(DaloError::AuditBlocked {
            reason: format!(
                "team manifest selected blocked skill{}: {}",
                if blocked.len() == 1 { "" } else { "s" },
                blocked.join(", ")
            ),
        })
    }
}

fn upsert_derived_source(
    config: &mut UserConfig,
    source: SourceConfig,
    team: &SourceConfig,
    declaration: &ManifestCatalog,
) -> DaloResult<()> {
    if let Some(position) = config
        .sources
        .iter()
        .position(|candidate| candidate.id == source.id)
    {
        if config.sources[position].declared_by != source.declared_by {
            let existing = config.sources[position].clone();
            return Err(derived_source_conflict(
                config,
                &existing,
                team,
                declaration,
                &source.id,
            ));
        }
        config.sources[position] = source;
    } else {
        config.sources.push(source);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn persist_reconciled_state(
    paths: &StorePaths,
    original_config: &UserConfig,
    original_lock: &catalog::SourceLock,
    original_approvals: &store::ApprovalsFile,
    config: &UserConfig,
    lock: &catalog::SourceLock,
    approvals: &store::ApprovalsFile,
) -> DaloResult<()> {
    if original_config == config && original_lock == lock && original_approvals == approvals {
        return Ok(());
    }
    catalog::write_source_lock(paths, lock)?;
    if let Err(error) = store::write_config(paths, config) {
        let _ = catalog::write_source_lock(paths, original_lock);
        return Err(error);
    }
    if let Err(error) = store::write_approvals(paths, approvals) {
        let _ = store::write_config(paths, original_config);
        let _ = catalog::write_source_lock(paths, original_lock);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ApprovalRecord;

    fn skill(source: &str, slot: &str, id: Option<&str>, path: &str) -> SkillRecord {
        SkillRecord {
            source_id: source.to_owned(),
            source_ref: format!("{source}:{slot}"),
            id: id.map(str::to_owned),
            slot_name: slot.to_owned(),
            path: std::path::PathBuf::from("/catalog").join(path),
            skill_file: std::path::PathBuf::from("/catalog")
                .join(path)
                .join("SKILL.md"),
            delivery: crate::inventory::SkillDelivery::Direct,
            description: None,
            requires: Vec::new(),
            owners: Vec::new(),
            tags: Vec::new(),
            compatibility: None,
            metadata: std::collections::BTreeMap::new(),
            binaries: Vec::new(),
        }
    }

    #[test]
    fn catalog_update_field_accepts_both_spellings_and_writes_the_short_name() {
        for field in ["update", "update_policy"] {
            let catalog: ManifestCatalog = toml::from_str(&format!(
                "id = \"internal\"\nurl = \"https://example.invalid/catalog.git\"\nversion = \"main\"\n{field} = \"track\"\n"
            )).expect("both catalog update spellings should parse");
            assert_eq!(catalog.update_policy, CatalogUpdatePolicy::Track);
            let serialized = toml::to_string(&catalog).expect("catalog should serialize");
            assert!(serialized.contains("update = \"track\""));
            assert!(!serialized.contains("update_policy"));
        }
    }

    #[test]
    fn empty_filters_select_everything() {
        let skills = vec![
            skill("team.marketing", "copy", Some("marketing.copy"), "copy"),
            skill("team.marketing", "seo", None, "seo"),
        ];
        let selected =
            apply_skill_filters("team.marketing", Path::new("/catalog"), &skills, &[], None)
                .expect("empty filter should select all");
        assert_eq!(selected, ["marketing.copy", "seo"]);
    }

    #[test]
    fn minus_only_uses_all_as_its_base() {
        let skills = vec![
            skill("team.marketing", "copy", None, "copy"),
            skill("team.marketing", "seo", None, "seo"),
        ];
        let selected = apply_skill_filters(
            "team.marketing",
            Path::new("/catalog"),
            &skills,
            &["-seo".to_owned()],
            None,
        )
        .expect("blacklist should filter all");
        assert_eq!(selected, ["copy"]);
    }

    #[test]
    fn plus_switches_to_whitelist_and_minus_wins() {
        let skills = vec![
            skill("team.marketing", "copy", None, "copy"),
            skill("team.marketing", "seo", None, "seo"),
        ];
        let selected = apply_skill_filters(
            "team.marketing",
            Path::new("/catalog"),
            &skills,
            &["+copy".to_owned(), "+seo".to_owned(), "-seo".to_owned()],
            None,
        )
        .expect("minus should win");
        assert_eq!(selected, ["copy"]);
    }

    #[test]
    fn bare_entry_switches_to_whitelist() {
        let skills = vec![
            skill("team.marketing", "copy", None, "copy"),
            skill("team.marketing", "seo", None, "seo"),
        ];
        let selected = apply_skill_filters(
            "team.marketing",
            Path::new("/catalog"),
            &skills,
            &["copy".to_owned()],
            None,
        )
        .expect("bare positive should select from an empty base");
        assert_eq!(selected, ["copy"]);
    }

    #[test]
    fn path_selectors_resolve_from_the_repository_root_or_the_declared_path() {
        let skills = vec![
            skill("team.ext", "review", None, ".agents/skills/group/review"),
            skill("team.ext", "lint", None, ".agents/skills/lint"),
        ];
        for selector in ["+group/review", "+.agents/skills/group/review", "+review"] {
            let selected = apply_skill_filters(
                "team.ext",
                Path::new("/catalog"),
                &skills,
                &[selector.to_owned()],
                Some(".agents/skills"),
            )
            .expect("scope-relative and root-relative selectors should both match");
            assert_eq!(selected, [".agents/skills/group/review"], "{selector}");
        }
        let error = apply_skill_filters(
            "team.ext",
            Path::new("/catalog"),
            &skills,
            &["+group/review".to_owned()],
            None,
        )
        .expect_err("without a declared path the selector stays root-relative");
        assert!(matches!(error, DaloError::SkillNotFound { .. }));
    }

    #[test]
    fn a_path_selector_matching_two_skills_across_roots_is_ambiguous() {
        let skills = vec![
            skill("team.ext", "a", None, "skills/x"),
            skill("team.ext", "b", None, "skills/skills/x"),
        ];
        let error = apply_skill_filters(
            "team.ext",
            Path::new("/catalog"),
            &skills,
            &["+skills/x".to_owned()],
            Some("skills"),
        )
        .expect_err("a selector naming two skills must not be guessed");
        assert!(matches!(error, DaloError::AmbiguousSkillReference { .. }));
    }

    #[test]
    fn a_stable_id_that_names_another_record_selects_by_path() {
        let skills = vec![
            skill("team.ext", "extra", None, "skills/extra"),
            skill("team.ext", "review", Some("extra"), "skills/group/review"),
        ];
        let selection = apply_skill_filters(
            "team.ext",
            Path::new("/catalog"),
            &skills,
            &["+group/review".to_owned()],
            Some("skills"),
        )
        .expect("the path names one record");
        assert_eq!(selection, ["skills/group/review"]);
        let delivered = skills
            .iter()
            .filter(|skill| catalog::skill_is_selected(skill, &selection, Path::new("/catalog")))
            .map(|skill| skill.slot_name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(delivered, ["review"]);
    }

    #[test]
    fn same_slot_records_are_selected_once_and_never_by_name() {
        let skills = vec![
            skill("team.ext", "review", None, "skills/a/review"),
            skill("team.ext", "review", None, "skills/b/review"),
        ];
        let all = apply_skill_filters("team.ext", Path::new("/catalog"), &skills, &[], None)
            .expect("all keeps one record per slot");
        assert_eq!(all, ["skills/a/review"]);
        let error = apply_skill_filters(
            "team.ext",
            Path::new("/catalog"),
            &skills,
            &["+review".to_owned()],
            None,
        )
        .expect_err("a slot name shared by two records is ambiguous");
        assert!(matches!(error, DaloError::AmbiguousSkillReference { .. }));
        let error = apply_skill_filters(
            "team.ext",
            Path::new("/catalog"),
            &skills,
            &["+skills/a/review".to_owned(), "+skills/b/review".to_owned()],
            None,
        )
        .expect_err("one slot cannot deliver two paths");
        assert!(
            error
                .to_string()
                .contains("multiple paths for slot `review`")
        );
    }

    #[test]
    fn read_manifest_should_reject_an_oversized_file() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let path = temp.path().join("dalo.toml");
        let oversized = vec![b'#'; (MAX_MANIFEST_BYTES + 1) as usize];
        std::fs::write(&path, &oversized).expect("manifest should be written");

        let error = read_manifest(&path).expect_err("oversized manifest should be rejected");

        assert!(matches!(error, DaloError::StateError { .. }));
        assert!(error.to_string().contains("safety limit"));
    }

    #[test]
    fn load_team_manifest_should_reject_unsafe_catalog_transport_before_reconciliation() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        std::fs::write(
            temp.path().join(TEAM_MANIFEST_FILE),
            "schema_version = 1\n\n[source]\nid = \"team\"\nkind = \"team\"\n\n[[catalog]]\nid = \"unsafe\"\nurl = \"ext::sh -c 'touch /tmp/dalo-rce'\"\nversion = \"main\"\n",
        )
        .expect("manifest should be written");

        let error = load_team_manifest(temp.path(), "team")
            .expect_err("unsafe catalog transport should be rejected before cloning");

        assert!(matches!(error, DaloError::UnsafeRemoteUrl));
    }

    #[test]
    fn candidate_error_wins_when_cleanup_also_fails() {
        let result: DaloResult<()> = finish_candidate_after_cleanup(
            Err(DaloError::AuditBlocked {
                reason: "blocked skill".to_owned(),
            }),
            Err(DaloError::StateError {
                reason: "cleanup failed".to_owned(),
            }),
        );
        assert!(matches!(result, Err(DaloError::AuditBlocked { .. })));
    }

    #[test]
    fn derived_source_ids_should_preserve_simple_names_and_disambiguate_dots() {
        assert_eq!(
            derived_source_id("company", "marketing"),
            "company.marketing"
        );

        let catalog_dot = derived_source_id("company", "x.y");
        let team_dot = derived_source_id("company.x", "y");
        assert_eq!(catalog_dot, "team-636f6d70616e79-catalog-782e79");
        assert_eq!(team_dot, "team-636f6d70616e792e78-catalog-79");
        assert_ne!(catalog_dot, team_dot);
        assert!(!catalog_dot.contains('.'));
        assert!(!team_dot.contains('.'));
        assert!(source::is_valid_source_id(&catalog_dot));
        assert!(source::is_valid_source_id(&team_dot));
    }

    #[test]
    fn dotted_namespace_migration_should_preserve_locks_and_approvals() {
        let team = SourceConfig {
            id: "company".to_owned(),
            kind: SourceKind::Team,
            path: PathBuf::from("/team"),
            subpath: None,
            priority: 10,
            namespace: None,
            enabled: true,
            trusted: true,
            url: None,
            branch: None,
            update_policy: Some("track".to_owned()),
            selection: Vec::new(),
            declared_by: None,
            declared_ref: None,
        };
        let declaration = ManifestCatalog {
            id: "x.y".to_owned(),
            url: "https://example.invalid/catalog.git".to_owned(),
            version: "main".to_owned(),
            update_policy: CatalogUpdatePolicy::Pin,
            path: None,
            skills: Vec::new(),
            priority: None,
            namespace: None,
        };
        let legacy_id = legacy_derived_source_id(&team.id, &declaration.id);
        let source_id = derived_source_id(&team.id, &declaration.id);
        let derived = SourceConfig {
            id: legacy_id.clone(),
            kind: SourceKind::Catalog,
            path: PathBuf::from("/catalog"),
            subpath: None,
            priority: 11,
            namespace: None,
            enabled: true,
            trusted: false,
            url: Some(declaration.url.clone()),
            branch: None,
            update_policy: Some("manifest".to_owned()),
            selection: Vec::new(),
            declared_by: Some(team.id.clone()),
            declared_ref: Some(declaration.version.clone()),
        };
        let config = UserConfig {
            version: crate::config::CONFIG_VERSION,
            settings: crate::config::Settings {
                autosync: false,
                sync_interval: None,
            },
            sources: vec![team.clone(), derived],
            targets: Vec::new(),
            instructions: crate::config::InstructionConfig::default(),
            plugins: crate::config::PluginConfig::default(),
            plugin_policy: Vec::new(),
            project_selections: None,
        };
        let mut lock = catalog::SourceLock::empty();
        lock.catalogs.push(CatalogLock {
            source_id: legacy_id.clone(),
            commit: "abc123".to_owned(),
            selected: vec!["copy".to_owned()],
            inventory: Vec::new(),
        });
        let mut approvals = store::ApprovalsFile::empty();
        approvals.approvals.extend([
            ApprovalRecord {
                scope: "source".to_owned(),
                value: legacy_id.clone(),
                granted_at_unix: None,
            },
            ApprovalRecord {
                scope: "skill".to_owned(),
                value: format!("{legacy_id}:copy"),
                granted_at_unix: None,
            },
        ]);

        let preview_error = preview_derived_source(&config, &team, &declaration, &source_id)
            .expect_err("dry-run should request the namespace migration");
        assert!(preview_error.to_string().contains(&legacy_id));
        assert!(preview_error.to_string().contains("requires migration"));
        assert!(!preview_error.to_string().contains("not cloned"));

        migrate_legacy_derived_state(
            &team,
            &declaration,
            &source_id,
            &config,
            &mut lock,
            &mut approvals,
        );

        assert!(lock.catalog(&legacy_id).is_none());
        assert_eq!(
            lock.catalog(&source_id).map(|entry| entry.commit.as_str()),
            Some("abc123")
        );
        assert!(
            approvals
                .approvals
                .iter()
                .any(|approval| { approval.scope == "source" && approval.value == source_id })
        );
        assert!(approvals.approvals.iter().any(|approval| {
            approval.scope == "skill" && approval.value == format!("{source_id}:copy")
        }));
    }

    #[test]
    fn derived_source_conflict_should_name_both_manifest_declarations() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let existing_root = temp.path().join("company");
        let incoming_root = temp.path().join("company-x");
        fs::create_dir_all(&existing_root).expect("existing team root should exist");
        fs::create_dir_all(&incoming_root).expect("incoming team root should exist");
        let existing_manifest = TeamManifest {
            schema_version: TEAM_MANIFEST_SCHEMA_VERSION,
            source: None,
            catalogs: vec![ManifestCatalog {
                id: "x.y".to_owned(),
                url: "https://example.invalid/existing.git".to_owned(),
                version: "main".to_owned(),
                update_policy: CatalogUpdatePolicy::Pin,
                path: None,
                skills: Vec::new(),
                priority: None,
                namespace: None,
            }],
            selection: None,
        };
        fs::write(
            existing_root.join(TEAM_MANIFEST_FILE),
            toml::to_string(&existing_manifest).expect("manifest should serialize"),
        )
        .expect("existing manifest should be written");
        let team_source = |id: &str, path: PathBuf| SourceConfig {
            id: id.to_owned(),
            kind: SourceKind::Team,
            path,
            subpath: None,
            priority: 10,
            namespace: None,
            enabled: true,
            trusted: true,
            url: None,
            branch: None,
            update_policy: Some("track".to_owned()),
            selection: Vec::new(),
            declared_by: None,
            declared_ref: None,
        };
        let existing_team = team_source("company", existing_root.clone());
        let incoming_team = team_source("company.x", incoming_root.clone());
        let existing = SourceConfig {
            id: "company.x.y".to_owned(),
            kind: SourceKind::Catalog,
            path: PathBuf::from("/catalog"),
            subpath: None,
            priority: 11,
            namespace: None,
            enabled: true,
            trusted: false,
            url: Some("https://example.invalid/existing.git".to_owned()),
            branch: None,
            update_policy: Some("manifest".to_owned()),
            selection: Vec::new(),
            declared_by: Some("company".to_owned()),
            declared_ref: Some("main".to_owned()),
        };
        let incoming_declaration = ManifestCatalog {
            id: "y".to_owned(),
            url: "https://example.invalid/incoming.git".to_owned(),
            version: "main".to_owned(),
            update_policy: CatalogUpdatePolicy::Pin,
            path: None,
            skills: Vec::new(),
            priority: None,
            namespace: None,
        };
        let config = UserConfig {
            version: crate::config::CONFIG_VERSION,
            settings: crate::config::Settings {
                autosync: false,
                sync_interval: None,
            },
            sources: vec![existing_team, incoming_team.clone(), existing.clone()],
            targets: Vec::new(),
            instructions: crate::config::InstructionConfig::default(),
            plugins: crate::config::PluginConfig::default(),
            plugin_policy: Vec::new(),
            project_selections: None,
        };
        assert!(source_matches_owned_declaration(&existing, "x.y"));
        assert!(!source_matches_owned_declaration(&existing, "y"));

        let error = derived_source_conflict(
            &config,
            &existing,
            &incoming_team,
            &incoming_declaration,
            "company.x.y",
        );
        let message = error.to_string();

        assert!(message.contains(&incoming_root.join(TEAM_MANIFEST_FILE).display().to_string()));
        assert!(message.contains(&existing_root.join(TEAM_MANIFEST_FILE).display().to_string()));
        assert!(message.contains("catalog `y`"));
        assert!(message.contains("catalog `x.y`"));
        assert!(!message.contains("independently configured"));
    }
}
