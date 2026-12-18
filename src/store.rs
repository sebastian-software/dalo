//! Store path resolution and managed state layout.

#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::{CONFIG_VERSION, UserConfig};
use crate::error::{DaloError, DaloResult, IoResultExt, shell_quote_path};
use crate::git;
use crate::lockfile::{USER_LOCK_SCHEMA_VERSION, UserLock};
use crate::store_io::{self, Persist, sync_directory};

/// Environment variable used to override the default store path.
pub const STORE_ENV_VAR: &str = "DALO_STORE";

/// Default store directory name below the user's home directory.
pub const DEFAULT_STORE_DIR: &str = ".dalo";

#[cfg(test)]
thread_local! {
    static CONFIG_READ_INVOCATIONS: Cell<usize> = const { Cell::new(0) };
    static COMPARABLE_PATH_INVOCATIONS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_path_io_invocations() {
    CONFIG_READ_INVOCATIONS.with(|count| count.set(0));
    COMPARABLE_PATH_INVOCATIONS.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn path_io_invocations() -> (usize, usize) {
    (
        CONFIG_READ_INVOCATIONS.with(Cell::get),
        COMPARABLE_PATH_INVOCATIONS.with(Cell::get),
    )
}

/// Current internal state schema version.
pub const STATE_SCHEMA_VERSION: u32 = 2;

/// Current approval schema version.
pub const APPROVALS_SCHEMA_VERSION: u32 = 1;

/// Fully resolved store path layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePaths {
    /// Store root.
    pub root: PathBuf,
    /// User-level MCP data within this store.
    pub mcp: McpStorePaths,
    /// User config path.
    pub config_file: PathBuf,
    /// Resolved user lock path.
    pub lock_file: PathBuf,
    /// Internal state path.
    pub state_file: PathBuf,
    /// Local approval state path.
    pub approvals_file: PathBuf,
    /// Coarse store lock path.
    pub lock_guard_file: PathBuf,
    /// Local source root.
    pub local_dir: PathBuf,
    /// Local skills directory.
    pub local_skills_dir: PathBuf,
    /// Local instruction pack directory.
    pub local_instructions_dir: PathBuf,
    /// Local canonical agent package directory.
    pub local_agents_dir: PathBuf,
    /// Immutable content-addressed approved local-tool closures.
    pub tools_dir: PathBuf,
    /// Immutable content-addressed verified release binaries.
    pub binaries_dir: PathBuf,
    /// Stable exposure paths for ready binaries.
    pub bin_dir: PathBuf,
    /// Immutable content-addressed generated skill derivations.
    pub generated_dir: PathBuf,
    /// Owned hook projections, dispatcher manifests, and reconciliation state.
    pub hooks_dir: PathBuf,
    /// Durable hook sidecar ownership state.
    pub hook_state_file: PathBuf,
    /// Immutable provider-native plugin artifacts and ownership state.
    pub plugins_dir: PathBuf,
    /// Durable provider-native plugin ownership state.
    pub plugin_state_file: PathBuf,
    /// Source checkout root.
    pub sources_dir: PathBuf,
    /// Catalog source lock path (pinned commits, selections, inventory snapshot).
    pub source_lock_file: PathBuf,
    /// Durable recovery record for an interrupted catalog advance.
    pub catalog_advance_file: PathBuf,
    /// Last team catalog declarations that sync had to skip, for diagnostics.
    pub team_catalog_failures_file: PathBuf,
    /// Lock coordinating catalog checks with catalog mutations.
    pub catalog_lock_file: PathBuf,
    /// Content-addressed security audit reports.
    pub audits_dir: PathBuf,
    /// Installed scheduler metadata.
    pub autosync_file: PathBuf,
    /// Durable outcome of the most recent scheduled run.
    pub autosync_run_file: PathBuf,
    /// Combined scheduled-run stdout log.
    pub autosync_log_file: PathBuf,
    /// Scheduled-run stderr log.
    pub autosync_error_log_file: PathBuf,
}

impl StorePaths {
    /// Build the path layout from a store root.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        let local_dir = root.join("local");

        Self {
            mcp: McpStorePaths::new(root.join("mcp")),
            config_file: root.join("config.toml"),
            lock_file: root.join("lock.toml"),
            state_file: root.join("state.toml"),
            approvals_file: root.join("approvals.toml"),
            lock_guard_file: root.join(".lock"),
            local_skills_dir: local_dir.join("skills"),
            local_instructions_dir: local_dir.join("instructions"),
            local_agents_dir: local_dir.join("agents"),
            tools_dir: root.join("tools"),
            binaries_dir: root.join("binaries"),
            bin_dir: root.join("bin"),
            generated_dir: root.join("generated"),
            hooks_dir: root.join("hooks"),
            hook_state_file: root.join("hooks/state.json"),
            plugins_dir: root.join("plugins"),
            plugin_state_file: root.join("plugins/state.json"),
            sources_dir: root.join("sources"),
            source_lock_file: root.join("source-lock.toml"),
            catalog_advance_file: root.join("catalog-advance.toml"),
            team_catalog_failures_file: root.join("team-catalog-failures.toml"),
            catalog_lock_file: root.join(".catalog.lock"),
            audits_dir: root.join("audits"),
            autosync_file: root.join("autosync.toml"),
            autosync_run_file: root.join("autosync-run.toml"),
            autosync_log_file: root.join("autosync.log"),
            autosync_error_log_file: root.join("autosync-error.log"),
            local_dir,
            root,
        }
    }
}

/// Files and directories of a user-level MCP store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStorePaths {
    /// The store root.
    pub root: PathBuf,
    /// `config.toml`.
    pub config: PathBuf,
    /// `local/`, the root of the built-in local source.
    pub local_root: PathBuf,
    /// `local/servers/`.
    pub local_servers: PathBuf,
    /// `.lock`, the advisory lock file.
    pub lock: PathBuf,
    /// `state.toml`, the write state of `sync`.
    pub state: PathBuf,
    /// `.hash-key`, the key of the display hashes.
    pub hash_key: PathBuf,
    /// `approvals.toml`: approvals, revoked markers and accepted risks.
    pub approvals: PathBuf,
    /// `bindings.toml`: machine-local credential bindings (header helpers).
    pub bindings: PathBuf,
    /// `logins/`, the state of running and recent harness logins.
    pub logins: PathBuf,
}

impl McpStorePaths {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            config: root.join("config.toml"),
            local_root: root.join("local"),
            local_servers: root.join("local").join("servers"),
            lock: root.join(".lock"),
            state: root.join("state.toml"),
            hash_key: root.join(".hash-key"),
            approvals: root.join("approvals.toml"),
            bindings: root.join("bindings.toml"),
            logins: root.join("logins"),
            root,
        }
    }
}

/// Internal materialization state.
///
/// Unknown fields are intentionally tolerated throughout this state model so
/// older binaries can read state written by newer binaries after additive
/// changes. Breaking changes still require a schema-version bump.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StateFile {
    /// Persisted schema version.
    pub schema_version: u32,
    /// Configured logical targets.
    pub targets: Vec<TargetState>,
    /// Canonical materialization directories derived from logical targets.
    #[serde(default)]
    pub materialization_dirs: Vec<MaterializationDirState>,
    /// Recorded owned skill symlinks.
    pub owned_skills: Vec<OwnedSkillState>,
    /// Explicitly protected unmanaged skills.
    #[serde(default)]
    pub protected_skills: Vec<ProtectedSkillState>,
    /// Additive fields written by a newer binary, preserved on rewrite.
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

/// Configured target state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TargetState {
    /// Logical target ID.
    pub id: String,
    /// Target directory.
    pub path: PathBuf,
    /// Canonical target directory used for de-duplication.
    pub canonical_path: PathBuf,
    /// Whether the target is enabled.
    pub enabled: bool,
    /// Additive fields written by a newer binary, preserved on rewrite.
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

impl TargetState {
    /// Provider type, falling back to the ID for legacy targets.
    #[must_use]
    pub fn provider_id(&self) -> &str {
        self.extra
            .get("instance_provider")
            .and_then(toml::Value::as_str)
            .unwrap_or(&self.id)
    }

    /// Stable native hook configuration root, when pinned for named instances.
    pub(crate) fn pinned_hook_root(&self) -> Option<&Path> {
        self.extra
            .get("instance_config_root")
            .and_then(toml::Value::as_str)
            .map(Path::new)
    }

    pub(crate) fn configured_hook_root(&self) -> Option<&Path> {
        if self.id == self.provider_id() {
            self.pinned_hook_root()
        } else {
            self.path.parent()
        }
    }
}

/// One physical materialization directory shared by one or more logical targets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterializationDirState {
    /// Canonical physical directory.
    pub path: PathBuf,
    /// Logical target IDs that use this directory.
    pub logical_targets: Vec<String>,
    /// Additive fields written by a newer binary, preserved on rewrite.
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

/// Recorded owned skill symlink.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnedSkillState {
    /// Target ID.
    pub target_id: String,
    /// Skill slot name.
    pub slot_name: String,
    /// Symlink path.
    pub link_path: PathBuf,
    /// Store path the symlink should point to.
    pub store_path: PathBuf,
    /// Additive fields written by a newer binary, preserved on rewrite.
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

/// Explicitly protected unmanaged skill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtectedSkillState {
    /// Logical target ID whose slot is protected.
    #[serde(default)]
    pub target_id: String,
    /// Skill slot name.
    pub slot_name: String,
    /// Legacy absolute path, retained only when it cannot be migrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Additive fields written by a newer binary, preserved on rewrite.
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

impl StateFile {
    /// Empty state for a new store.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            targets: Vec::new(),
            materialization_dirs: Vec::new(),
            owned_skills: Vec::new(),
            protected_skills: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Recompute the canonical materialization directories from the enabled
    /// logical targets. `logical_targets` is sorted so a directory shared by
    /// several targets gets a deterministic representative. The rebuild is
    /// rejected if opaque metadata from two previous directories conflicts.
    pub fn rebuild_materialization_dirs(&mut self) -> DaloResult<()> {
        self.rebuild_materialization_dirs_with_conflict_policy(true)
    }

    /// Rebuild after removing a logical target. Removal must remain available
    /// even when unrelated future metadata cannot be merged losslessly, so
    /// conflicting opaque fields are dropped instead of wedging the unlink.
    pub(crate) fn rebuild_materialization_dirs_for_removal(&mut self) -> DaloResult<()> {
        self.rebuild_materialization_dirs_with_conflict_policy(false)
    }

    fn rebuild_materialization_dirs_with_conflict_policy(
        &mut self,
        reject_conflicts: bool,
    ) -> DaloResult<()> {
        let mut grouped: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for target in self.targets.iter().filter(|target| target.enabled) {
            grouped
                .entry(target.canonical_path.clone())
                .or_default()
                .push(target.id.clone());
        }
        let mut rebuilt = Vec::with_capacity(grouped.len());
        for (path, mut logical_targets) in grouped {
            logical_targets.sort();
            let mut extra = BTreeMap::new();
            let mut conflicting_fields = BTreeSet::new();
            for previous in self.materialization_dirs.iter().filter(|previous| {
                previous.path == path
                    || previous
                        .logical_targets
                        .iter()
                        .any(|target| logical_targets.contains(target))
            }) {
                for (key, value) in &previous.extra {
                    if conflicting_fields.contains(key) {
                        continue;
                    }
                    if let Some(existing) = extra.get(key) {
                        if existing != value {
                            if reject_conflicts {
                                return Err(DaloError::StateMetadataConflict {
                                    path,
                                    field: key.clone(),
                                });
                            }
                            extra.remove(key);
                            conflicting_fields.insert(key.clone());
                        }
                    } else {
                        extra.insert(key.clone(), value.clone());
                    }
                }
            }
            rebuilt.push(MaterializationDirState {
                extra,
                path,
                logical_targets,
            });
        }
        self.materialization_dirs = rebuilt;
        Ok(())
    }
}

/// Local approval state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalsFile {
    /// Persisted schema version.
    pub schema_version: u32,
    /// Approval records.
    pub approvals: Vec<ApprovalRecord>,
}

/// One local approval record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRecord {
    /// Approval scope, such as `skill`, `agent`, `tool`, `source`, `author`, or `org`.
    pub scope: String,
    /// Approved identifier.
    pub value: String,
    /// Unix timestamp recorded when Dalo granted this approval.
    ///
    /// Older ledgers do not carry this optional context and remain readable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub granted_at_unix: Option<u64>,
}

impl ApprovalRecord {
    /// Construct one newly granted approval with its durable grant timestamp.
    #[must_use]
    pub fn granted(scope: String, value: String) -> Self {
        Self {
            scope,
            value,
            granted_at_unix: Some(now_unix()),
        }
    }

    /// Whether this record has the same stable approval identity.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        self.scope == other.scope && self.value == other.value
    }
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

impl ApprovalsFile {
    /// Empty approvals for a new store.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            schema_version: APPROVALS_SCHEMA_VERSION,
            approvals: Vec::new(),
        }
    }
}

/// Init operation status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InitOperationStatus {
    /// Operation would run in dry-run mode.
    Planned,
    /// Operation created or initialized something.
    Created,
    /// Requested state already existed.
    Existing,
    /// Existing state was corrupt and was regenerated.
    Repaired,
}

impl InitOperationStatus {
    /// Status label for text output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Created => "created",
            Self::Existing => "existing",
            Self::Repaired => "repaired",
        }
    }
}

/// Init operation action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InitOperationAction {
    /// Directory creation.
    CreateDir,
    /// TOML file write.
    WriteFile,
    /// Git repository initialization.
    GitInit,
}

impl InitOperationAction {
    /// Action label for text output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CreateDir => "create_dir",
            Self::WriteFile => "write_file",
            Self::GitInit => "git_init",
        }
    }
}

/// One init operation report entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InitOperation {
    /// Operation action.
    pub action: InitOperationAction,
    /// Operation target path.
    pub path: PathBuf,
    /// Operation status.
    pub status: InitOperationStatus,
}

/// Init command report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InitReport {
    /// Store root.
    pub store: PathBuf,
    /// Whether the command ran as dry-run.
    pub dry_run: bool,
    /// Operation results.
    pub operations: Vec<InitOperation>,
    /// Existing store files that still need manual attention.
    pub validation_warnings: Vec<InitValidationWarning>,
}

/// A persisted store file that remained invalid after initialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InitValidationWarning {
    /// Invalid store file.
    pub path: PathBuf,
    /// Validation error with parse or schema location details when available.
    pub message: String,
}

/// Resolve the store path from CLI input, environment, or default.
pub fn resolve_store_path(explicit: Option<&Path>) -> DaloResult<PathBuf> {
    let candidate = if let Some(path) = explicit {
        path.to_path_buf()
    } else if let Some(path) = env::var_os(STORE_ENV_VAR) {
        PathBuf::from(path)
    } else {
        home_dir()?.join(DEFAULT_STORE_DIR)
    };

    absolute_path(&expand_user_path(&candidate)?)
}

/// Scope context for rendering copyable Dalo commands in hints and diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandScope {
    /// Default user store (`~/.dalo` or `DALO_STORE`).
    Global {
        /// Resolved store path.
        store_root: PathBuf,
    },
    /// Project-scoped store (`<project>/.dalo` governed by `dalo-project.toml`).
    Project {
        /// Project root directory containing `dalo-project.toml`.
        project_root: PathBuf,
    },
    /// Explicit non-default store (`--store PATH`).
    ExplicitStore {
        /// Explicit store path.
        store_root: PathBuf,
    },
}

impl CommandScope {
    /// Infer the command scope for a resolved store path.
    #[must_use]
    pub fn for_store(store_root: &Path) -> Self {
        if env::var_os(STORE_ENV_VAR).is_some()
            && resolve_store_path(None).ok().is_some_and(|default_store| {
                comparable_path(&default_store) == comparable_path(store_root)
            })
        {
            return Self::Global {
                store_root: store_root.to_path_buf(),
            };
        }
        if let Some(project_root) = project_root_for_store(store_root) {
            return Self::Project { project_root };
        }
        if resolve_store_path(None).ok().is_some_and(|default_store| {
            comparable_path(&default_store) == comparable_path(store_root)
        }) {
            return Self::Global {
                store_root: store_root.to_path_buf(),
            };
        }
        Self::ExplicitStore {
            store_root: store_root.to_path_buf(),
        }
    }

    /// Format a copyable `dalo ...` command for this scope.
    #[must_use]
    pub fn command(&self, arguments: &str) -> String {
        let rewritten = match self {
            Self::Project { .. } => rewrite_project_arguments(arguments),
            Self::Global { .. } | Self::ExplicitStore { .. } => arguments.to_owned(),
        };
        let prefix = self.command_prefix();
        if rewritten.is_empty() {
            prefix
        } else {
            format!("{prefix}{rewritten}")
        }
    }

    fn command_prefix(&self) -> String {
        match self {
            Self::Global { store_root } => {
                let cwd_in_project = env::var_os(STORE_ENV_VAR).is_none()
                    && env::current_dir()
                        .ok()
                        .and_then(|cwd| crate::project::discover(&cwd).ok())
                        .flatten()
                        .is_some();
                if cwd_in_project {
                    format!("dalo --store {} ", shell_quote_path(store_root))
                } else if resolve_store_path(None).ok().is_some_and(|default_store| {
                    comparable_path(&default_store) == comparable_path(store_root)
                }) {
                    "dalo ".to_owned()
                } else {
                    format!("dalo --store {} ", shell_quote_path(store_root))
                }
            }
            Self::Project { project_root } => {
                let cwd_discovers_same_project = env::var_os(STORE_ENV_VAR).is_none()
                    && env::current_dir()
                        .ok()
                        .and_then(|cwd| crate::project::discover(&cwd).ok())
                        .flatten()
                        .is_some_and(|discovered| {
                            comparable_path(&discovered) == comparable_path(project_root)
                        });
                if cwd_discovers_same_project {
                    "dalo ".to_owned()
                } else {
                    format!("dalo --project {} ", shell_quote_path(project_root))
                }
            }
            Self::ExplicitStore { store_root } => {
                format!("dalo --store {} ", shell_quote_path(store_root))
            }
        }
    }
}

fn project_root_for_store(store_root: &Path) -> Option<PathBuf> {
    if store_root.file_name() != Some(std::ffi::OsStr::new(DEFAULT_STORE_DIR)) {
        return None;
    }
    let parent = store_root.parent()?;
    if crate::project::is_project_store(store_root) {
        return Some(parent.to_path_buf());
    }
    let is_default_home_store = resolve_store_path(None).ok().is_some_and(|default_store| {
        comparable_path(&default_store) == comparable_path(store_root)
    });
    if !is_default_home_store && parent.join(crate::project::MANIFEST).is_file() {
        return Some(parent.to_path_buf());
    }
    None
}

fn rewrite_project_arguments(arguments: &str) -> String {
    match arguments.trim() {
        "sync" | "sync --check" | "init" => "install".to_owned(),
        "--dry-run sync" | "--dry-run sync --check" => "--dry-run install".to_owned(),
        "--json sync" | "--json sync --check" => "--json install".to_owned(),
        "--dry-run --json sync" | "--json --dry-run sync" => "--dry-run --json install".to_owned(),
        _ => arguments.to_owned(),
    }
}

/// Build a copyable Dalo command for a resolved store.
///
/// Preserves the store's scope: global default stores omit flags (or emit
/// `--global` when invoked inside a project directory), project stores emit
/// bare `dalo ...` (or `--project <root>`) and map `sync`/`init` to `install`,
/// and explicit custom stores emit a shell-quoted `--store`.
#[must_use]
pub fn dalo_command(store_root: &Path, arguments: &str) -> String {
    CommandScope::for_store(store_root).command(arguments)
}

/// Add the resolved store or project scope to embedded inline-code Dalo
/// commands when needed. A complete command may also begin the text, as in a
/// doctor's `next_command`. Existing explicit `--store` commands and prose
/// such as "dalo store" are left intact.
#[must_use]
pub fn contextualize_dalo_commands(store_root: &Path, text: &str) -> String {
    let scope = CommandScope::for_store(store_root);
    let prefix = scope.command_prefix();
    let is_project = matches!(scope, CommandScope::Project { .. });
    if prefix == "dalo " && !is_project {
        return text.to_owned();
    }

    let mut contextualized = String::with_capacity(text.len() + prefix.len());
    let mut remaining = text;
    while let Some(index) = remaining.find("dalo ") {
        contextualized.push_str(&remaining[..index]);
        let after_command = &remaining[index + "dalo ".len()..];
        let command = after_command
            .split(|character: char| character.is_whitespace() || character == '`')
            .next()
            .unwrap_or_default();
        if (index == 0 || remaining[..index].ends_with('`'))
            && matches!(
                command,
                "init"
                    | "install"
                    | "status"
                    | "next"
                    | "sync"
                    | "approve"
                    | "target"
                    | "source"
                    | "resolve"
                    | "audit"
                    | "adopt"
                    | "instructions"
                    | "autosync"
                    | "doctor"
                    | "agent"
                    | "team"
                    | "mcp"
                    | "--dry-run"
                    | "--json"
            )
        {
            contextualized.push_str(&prefix);
            if is_project {
                if let Some(rest) = after_command.strip_prefix("sync --check")
                    && (rest.is_empty() || rest.starts_with([' ', '`', '\n', ',', '.', ';']))
                {
                    contextualized.push_str("install");
                    remaining = rest;
                    continue;
                }
                if let Some(rest) = after_command.strip_prefix("sync")
                    && (rest.is_empty() || rest.starts_with([' ', '`', '\n', ',', '.', ';']))
                {
                    contextualized.push_str("install");
                    remaining = rest;
                    continue;
                }
                if let Some(rest) = after_command.strip_prefix("--dry-run sync")
                    && (rest.is_empty() || rest.starts_with([' ', '`', '\n', ',', '.', ';']))
                {
                    contextualized.push_str("--dry-run install");
                    remaining = rest;
                    continue;
                }
            }
        } else {
            contextualized.push_str("dalo ");
        }
        remaining = after_command;
    }
    contextualized.push_str(remaining);
    contextualized
}

/// Resolve a possibly relative path to an absolute path without requiring the
/// final path to exist.
pub fn absolute_path(path: &Path) -> DaloResult<PathBuf> {
    Ok(absolute_path_from(path, env::current_dir)?)
}

/// [`absolute_path`] with the current directory supplied by `cwd`, which is
/// read only for a relative path: canonical when the path exists, otherwise
/// joined to `cwd` and left unnormalized.
pub(crate) fn absolute_path_from(
    path: &Path,
    cwd: impl FnOnce() -> std::io::Result<PathBuf>,
) -> std::io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd()?.join(path)
    };
    Ok(absolute.canonicalize().unwrap_or(absolute))
}

/// Resolve a symlink target using the same rules the OS uses for links.
#[must_use]
pub fn resolve_link_target(link_path: &Path, target: &Path) -> PathBuf {
    if target.is_absolute() {
        return target.to_path_buf();
    }
    link_path
        .parent()
        .map_or_else(|| target.to_path_buf(), |parent| parent.join(target))
}

/// Normalize a path for identity/prefix comparisons, canonicalizing the longest
/// existing prefix and preserving any missing tail.
#[must_use]
pub fn comparable_path(path: &Path) -> PathBuf {
    #[cfg(test)]
    COMPARABLE_PATH_INVOCATIONS.with(|count| count.set(count.get() + 1));

    comparable_path_uncounted(path)
}

fn comparable_path_uncounted(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }

    let mut candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut tail = Vec::<OsString>::new();
    loop {
        if let Ok(canonical) = candidate.canonicalize() {
            let mut comparable = canonical;
            for component in tail.iter().rev() {
                comparable.push(component);
            }
            return comparable;
        }
        let Some(name) = candidate.file_name().map(|name| name.to_os_string()) else {
            return candidate;
        };
        tail.push(name);
        if !candidate.pop() {
            return path.to_path_buf();
        }
    }
}

/// Whether `path` is equal to or below `root`, after comparable normalization.
#[must_use]
pub fn path_is_same_or_descendant(path: &Path, root: &Path) -> bool {
    let path = comparable_path(path);
    let root = comparable_path(root);
    path == root || path.starts_with(root)
}

/// Initialize the dalo store.
pub fn init_store(store_root: PathBuf, dry_run: bool) -> DaloResult<InitReport> {
    validate_store_path(&store_root)?;

    let paths = StorePaths::new(store_root);
    let mut operations = Vec::new();

    for directory in [
        &paths.root,
        &paths.local_dir,
        &paths.local_skills_dir,
        &paths.local_instructions_dir,
        &paths.local_agents_dir,
        &paths.tools_dir,
        &paths.generated_dir,
        &paths.sources_dir,
        &paths.audits_dir,
    ] {
        operations.push(ensure_dir(directory, dry_run)?);
    }

    operations.push(ensure_toml_file(
        &paths.config_file,
        &UserConfig::default_for_store(&paths.root),
        dry_run,
    )?);
    operations.push(ensure_toml_file(
        &paths.lock_file,
        &UserLock::empty(),
        dry_run,
    )?);
    operations.push(ensure_state_file(&paths, dry_run)?);
    operations.push(ensure_toml_file(
        &paths.approvals_file,
        &ApprovalsFile::empty(),
        dry_run,
    )?);
    operations.push(ensure_git_repo(&paths.local_dir, dry_run)?);

    let validation_warnings = validate_initialized_store(&paths);

    Ok(InitReport {
        store: paths.root,
        dry_run,
        operations,
        validation_warnings,
    })
}

fn validate_initialized_store(paths: &StorePaths) -> Vec<InitValidationWarning> {
    let checks = [
        (&paths.config_file, read_config(paths).map(|_| ())),
        (&paths.lock_file, read_user_lock(paths).map(|_| ())),
        (&paths.approvals_file, read_approvals(paths).map(|_| ())),
        (&paths.state_file, read_state(paths).map(|_| ())),
    ];

    checks
        .into_iter()
        .filter(|(path, _)| path.exists())
        .filter_map(|(path, result)| {
            result.err().map(|error| InitValidationWarning {
                path: path.clone(),
                message: error.to_string(),
            })
        })
        .collect()
}

/// Read the initialized store state file.
pub fn read_state(paths: &StorePaths) -> DaloResult<StateFile> {
    read_state_inner(paths, true)
}

/// Read state for removing an invalid target without applying target validation.
pub(crate) fn read_state_for_target_recovery(paths: &StorePaths) -> DaloResult<StateFile> {
    read_state_inner(paths, false)
}

fn read_state_inner(paths: &StorePaths, validate_targets: bool) -> DaloResult<StateFile> {
    if !paths.state_file.exists() {
        if paths.config_file.exists()
            && paths.approvals_file.exists()
            && read_raw_config_version(paths).ok() == Some(CONFIG_VERSION)
        {
            let config = read_config(paths)?;
            let state = state_from_configured_targets(&config.targets)?;
            if validate_targets {
                crate::target::validate_target_state(
                    &state,
                    !crate::project::is_project_store(&paths.root),
                )
                .map_err(|reason| DaloError::StateError {
                    reason: format!(
                        "state configuration in `{}` contains an incompatible or invalid target entry: {reason}; upgrade Dalo or run `dalo target unlink <id>` to remove it",
                        paths.config_file.display()
                    ),
                })?;
            }
            return Ok(state);
        }
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    let content =
        store_io::read_regular_text(&paths.state_file).io_context("read", &paths.state_file)?;
    let mut state: StateFile =
        toml::from_str(&content).map_err(|error| DaloError::CorruptState {
            path: paths.state_file.clone(),
            reason: error.to_string(),
        })?;
    if !matches!(state.schema_version, 1 | STATE_SCHEMA_VERSION) {
        return Err(DaloError::UnsupportedSchema {
            path: paths.state_file.clone(),
            version: state.schema_version,
            supported: STATE_SCHEMA_VERSION,
        });
    }
    if state.schema_version == 1
        && state.targets.iter().any(|target| {
            target.extra.contains_key("instance_provider")
                || target.extra.contains_key("instance_config_root")
        })
    {
        return Err(DaloError::CorruptState { path: paths.state_file.clone(), reason: "schema 1 contains a reserved named-target field; remove or rename it before migration".to_owned() });
    }
    // In a declarative v3 store, `config.toml`'s `[[targets]]` are authoritative
    // even when empty, while `state.toml` retains ownership/materialization caches.
    if paths.config_file.exists()
        && read_raw_config_version(paths).ok() == Some(CONFIG_VERSION)
        && let Ok(config) = read_config(paths)
        && !crate::project::is_project_store(&paths.root)
    {
        let existing_extras = state
            .targets
            .iter()
            .map(|t| (t.id.clone(), t.extra.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut declared_targets = state_from_configured_targets(&config.targets)?.targets;
        for target in &mut declared_targets {
            if let Some(extra) = existing_extras.get(&target.id) {
                for (key, value) in extra {
                    target
                        .extra
                        .entry(key.clone())
                        .or_insert_with(|| value.clone());
                }
            }
        }
        if state.targets != declared_targets {
            state.targets = declared_targets;
            state.rebuild_materialization_dirs()?;
        }
    }
    if validate_targets {
        crate::target::validate_target_state(
            &state,
            !crate::project::is_project_store(&paths.root),
        )
        .map_err(|reason| DaloError::StateError {
            reason: format!(
                "state file `{}` contains an incompatible or invalid target entry: {reason}; upgrade Dalo or run `dalo target unlink <id>` to remove it",
                paths.state_file.display()
            ),
        })?;
    }
    state.schema_version = STATE_SCHEMA_VERSION;
    // Lazy migration: `materialization_dirs` was added after the initial schema
    // without a version bump. A state written before it exists has no block, which
    // would make `sync` treat every owned skill as orphaned and remove its symlink.
    // Reconstruct it from the targets when it is missing but targets are present.
    if state.materialization_dirs.is_empty() && !state.targets.is_empty() {
        state.rebuild_materialization_dirs()?;
    }
    migrate_protected_skills(&mut state);

    Ok(state)
}

fn migrate_protected_skills(state: &mut StateFile) {
    let mut migrated = Vec::new();
    for protected in std::mem::take(&mut state.protected_skills) {
        if !protected.target_id.is_empty() {
            migrated.push(protected);
            continue;
        }
        let Some(path) = protected.path.as_ref() else {
            migrated.push(protected);
            continue;
        };
        let Some(dir) = state
            .materialization_dirs
            .iter()
            .find(|dir| dir.path.join(&protected.slot_name) == *path)
        else {
            migrated.push(protected);
            continue;
        };
        for target_id in &dir.logical_targets {
            migrated.push(ProtectedSkillState {
                target_id: target_id.clone(),
                slot_name: protected.slot_name.clone(),
                path: None,
                extra: protected.extra.clone(),
            });
        }
    }
    migrated.sort_by(|left, right| {
        left.target_id
            .cmp(&right.target_id)
            .then_with(|| left.slot_name.cmp(&right.slot_name))
            .then_with(|| left.path.cmp(&right.path))
    });
    migrated.dedup();
    state.protected_skills = migrated;
}

/// Read the raw persisted schema version of `config.toml` without upgrading it in memory.
pub fn read_raw_config_version(paths: &StorePaths) -> DaloResult<u32> {
    if !paths.config_file.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }
    let content =
        store_io::read_regular_text(&paths.config_file).io_context("read", &paths.config_file)?;
    let config: UserConfig = parse_store_toml(&paths.config_file, &content)?;
    Ok(config.version)
}

/// Convert `StateFile` targets into declarative `config.toml` target entries.
#[must_use]
pub fn configured_targets_from_state(state: &StateFile) -> Vec<crate::config::ConfiguredTarget> {
    state
        .targets
        .iter()
        .map(|target| {
            let provider = target
                .extra
                .get("instance_provider")
                .and_then(toml::Value::as_str)
                .map(str::to_owned);
            let config_root = target.pinned_hook_root().map(Path::to_path_buf);
            crate::config::ConfiguredTarget {
                id: target.id.clone(),
                path: target.path.clone(),
                provider,
                config_root,
                enabled: target.enabled,
            }
        })
        .collect()
}

/// Reconstruct a derived `StateFile` from declarative `config.toml` targets.
pub fn state_from_configured_targets(
    targets: &[crate::config::ConfiguredTarget],
) -> DaloResult<StateFile> {
    let mut state = StateFile {
        schema_version: STATE_SCHEMA_VERSION,
        targets: Vec::with_capacity(targets.len()),
        materialization_dirs: Vec::new(),
        owned_skills: Vec::new(),
        protected_skills: Vec::new(),
        extra: BTreeMap::new(),
    };
    for target in targets {
        let canonical_path = target
            .path
            .canonicalize()
            .unwrap_or_else(|_| target.path.clone());
        let mut extra = BTreeMap::new();
        if let Some(provider) = &target.provider {
            extra.insert(
                "instance_provider".to_owned(),
                toml::Value::String(provider.clone()),
            );
        }
        if let Some(config_root) = &target.config_root
            && let Some(raw) = config_root.to_str()
        {
            extra.insert(
                "instance_config_root".to_owned(),
                toml::Value::String(raw.to_owned()),
            );
        }
        state.targets.push(TargetState {
            id: target.id.clone(),
            path: target.path.clone(),
            canonical_path,
            enabled: target.enabled,
            extra,
        });
    }
    if !state.targets.is_empty() {
        state.rebuild_materialization_dirs()?;
    }
    Ok(state)
}

/// Mirror `state.targets` into declarative `config.toml` when the user config exists
/// and this is not a project store.
pub(crate) fn sync_config_targets_from_state(
    paths: &StorePaths,
    state: &StateFile,
) -> DaloResult<()> {
    if !paths.config_file.exists() || crate::project::is_project_store(&paths.root) {
        return Ok(());
    }
    let mut config = read_config(paths)?;
    let configured = configured_targets_from_state(state);
    if config.targets != configured {
        config.targets = configured;
        write_config(paths, &config)?;
    }
    Ok(())
}

/// Read the initialized user config.
pub fn read_config(paths: &StorePaths) -> DaloResult<UserConfig> {
    #[cfg(test)]
    CONFIG_READ_INVOCATIONS.with(|count| count.set(count.get() + 1));

    if !paths.config_file.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    let content =
        store_io::read_regular_text(&paths.config_file).io_context("read", &paths.config_file)?;
    let mut config: UserConfig = parse_store_toml(&paths.config_file, &content)?;
    if !(1..=CONFIG_VERSION).contains(&config.version) {
        return Err(DaloError::UnsupportedSchema {
            path: paths.config_file.clone(),
            version: config.version,
            supported: CONFIG_VERSION,
        });
    }
    // Retain legacy provenance until explicit migration. An unrelated config
    // write must not make an empty target list authoritative over 1.x state.
    ensure_unique_source_ids(&paths.config_file, &config)?;
    validate_source_paths_within_store(paths, &config)?;
    for source in &config.sources {
        if let Some(subpath) = &source.subpath
            && (source.kind != crate::source::SourceKind::Team
                || crate::source::validate_source_subpath(subpath).is_err())
        {
            return Err(DaloError::FileParse {
                path: paths.config_file.clone(),
                reason: format!(
                    "source `{}` has an invalid subpath; only team sources may use a relative directory inside their checkout",
                    source.id
                ),
            });
        }
    }
    validate_plugin_config(&paths.config_file, &config)?;
    // Derived from the store, not from config.toml, so an edited or copied
    // config cannot move a project store out of project resolution.
    config.project_selections = crate::project::is_project_store(&paths.root)
        .then(|| crate::project::declared_selections(&paths.root));
    Ok(config)
}

fn validate_plugin_config(path: &Path, config: &UserConfig) -> DaloResult<()> {
    let mut direct = std::collections::BTreeSet::new();
    for reference in &config.plugins.direct {
        if !valid_source_qualified_plugin_ref(reference) || !direct.insert(reference) {
            return Err(DaloError::FileParse {
                path: path.to_path_buf(),
                reason: format!("invalid or duplicate direct plugin reference `{reference}`"),
            });
        }
    }
    if !config
        .plugins
        .direct
        .windows(2)
        .all(|pair| pair[0] < pair[1])
    {
        return Err(DaloError::FileParse {
            path: path.to_path_buf(),
            reason: "plugins.direct must be sorted".to_owned(),
        });
    }
    let mut rule_ids = std::collections::BTreeSet::new();
    for policy in &config.plugin_policy {
        if !valid_plugin_name(&policy.rule_id) || !rule_ids.insert(policy.rule_id.as_str()) {
            return Err(DaloError::FileParse {
                path: path.to_path_buf(),
                reason: format!(
                    "invalid or duplicate plugin policy rule_id `{}`",
                    policy.rule_id
                ),
            });
        }
        if !valid_source_qualified_plugin_ref(&policy.plugin) || policy.reason.trim().is_empty() {
            return Err(DaloError::FileParse {
                path: path.to_path_buf(),
                reason: format!("invalid plugin policy `{}`", policy.rule_id),
            });
        }
    }
    Ok(())
}

fn valid_source_qualified_plugin_ref(reference: &str) -> bool {
    let mut parts = reference.split(':');
    let (Some(source), Some(selector), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !source.is_empty()
        && !selector.is_empty()
        && !source.contains(['#', '/', '\\'])
        && !selector.contains(['#', '/', '\\'])
}

fn valid_plugin_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

/// Reject a hand-edited config that declares the same source id twice.
///
/// The resolver keys sources by id in a map (last write wins), so a duplicate
/// would silently drop a source while `list`/`status` still show both. Fail
/// loudly instead with the offending id.
fn ensure_unique_source_ids(path: &Path, config: &UserConfig) -> DaloResult<()> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    for source in &config.sources {
        let folded = source.id.to_ascii_lowercase();
        if let Some(existing) = seen.insert(folded, source.id.as_str()) {
            let reason = if existing == source.id {
                format!("duplicate source id `{}`", source.id)
            } else {
                format!(
                    "source id `{}` collides case-insensitively with `{existing}`",
                    source.id
                )
            };
            return Err(DaloError::FileParse {
                path: path.to_path_buf(),
                reason,
            });
        }
    }

    Ok(())
}

/// Ensure every configured source checkout path stays inside this store root so
/// copying or moving a store directory cannot silently mutate or delete another
/// store's checkouts.
fn validate_source_paths_within_store(paths: &StorePaths, config: &UserConfig) -> DaloResult<()> {
    let store_root = comparable_path_uncounted(&paths.root);
    let mut sources_root: Option<PathBuf> = None;
    for source in &config.sources {
        if fs::symlink_metadata(&source.path)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            return Err(DaloError::StateError {
                reason: format!(
                    "source `{}` path `{}` must not be a symlink; update `{}` before running commands against this store",
                    source.id,
                    source.path.display(),
                    paths.config_file.display()
                ),
            });
        }
        let source_path = comparable_path_uncounted(&source.path);
        let contained = match source.kind {
            crate::source::SourceKind::Local => source_path.starts_with(&store_root),
            crate::source::SourceKind::Team | crate::source::SourceKind::Catalog => {
                let root = sources_root
                    .get_or_insert_with(|| comparable_path_uncounted(&paths.sources_dir));
                source_path.starts_with(&*root)
            }
        };
        if !contained {
            return Err(DaloError::StateError {
                reason: format!(
                    "source `{}` path `{}` lies outside store `{}`; update `{}` before running commands against this store",
                    source.id,
                    source.path.display(),
                    paths.root.display(),
                    paths.config_file.display()
                ),
            });
        }
    }
    Ok(())
}

/// Whether `dalo sync` rebuilds a missing `lock.toml` from an empty baseline.
///
/// That holds only when no `lock.toml` directory entry exists at all, and the
/// store is declarative: `config.toml` is at the current version and
/// `approvals.toml` is present. Any other store without a lock is not
/// initialized, and an existing entry is always read as is, so a dangling
/// `lock.toml` symlink is refused rather than replaced with a regular file.
///
/// # Errors
///
/// Returns the approvals error when `approvals.toml` cannot be read, is
/// malformed, or carries an unsupported schema. The rebuild must not start,
/// and so must not deliver anything, against approvals it cannot honor.
pub fn missing_user_lock_is_rebuildable(paths: &StorePaths) -> DaloResult<bool> {
    match fs::symlink_metadata(&paths.lock_file) {
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).io_context("inspect", &paths.lock_file);
        }
    }
    if !paths.config_file.exists()
        || !paths.approvals_file.exists()
        || read_raw_config_version(paths).ok() != Some(crate::config::CONFIG_VERSION)
    {
        return Ok(false);
    }
    read_approvals(paths)?;
    Ok(true)
}

/// Read the user lock, or an empty lock while `dalo sync` rebuilds a missing
/// one (see [`missing_user_lock_is_rebuildable`]).
pub fn read_user_lock_or_rebuild_baseline(paths: &StorePaths) -> DaloResult<UserLock> {
    if missing_user_lock_is_rebuildable(paths)? {
        return Ok(UserLock::empty());
    }
    read_user_lock(paths)
}

/// Read the resolved user lock and validate its schema version.
pub fn read_user_lock(paths: &StorePaths) -> DaloResult<UserLock> {
    // Only an absent entry means "not initialized". A dangling symlink falls
    // through to the read below, whose error names the broken `lock.toml`.
    if fs::symlink_metadata(&paths.lock_file).is_err() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    let content =
        store_io::read_regular_text(&paths.lock_file).io_context("read", &paths.lock_file)?;
    let mut lock: UserLock = parse_store_toml(&paths.lock_file, &content)?;
    if !matches!(lock.schema_version, 1..=5) && lock.schema_version != USER_LOCK_SCHEMA_VERSION {
        return Err(DaloError::UnsupportedSchema {
            path: paths.lock_file.clone(),
            version: lock.schema_version,
            supported: USER_LOCK_SCHEMA_VERSION,
        });
    }

    lock.schema_version = USER_LOCK_SCHEMA_VERSION;

    Ok(lock)
}

/// Write the user config atomically.
pub fn write_config(paths: &StorePaths, config: &UserConfig) -> DaloResult<()> {
    if !paths.root.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    write_toml_atomic(&paths.config_file, config)
}

/// Write the user config like [`write_config`] and return how to undo
/// exactly that write if a later step of the same command fails.
pub(crate) fn write_config_with_undo(
    paths: &StorePaths,
    config: &UserConfig,
) -> DaloResult<StoreFileUndo> {
    if !paths.root.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    write_toml_with_undo(&paths.config_file, config)
}

/// Write the resolved user lock like [`write_user_lock`] and return how to
/// undo exactly that write if a later step of the same command fails.
pub(crate) fn write_user_lock_with_undo(
    paths: &StorePaths,
    lock: &UserLock,
) -> DaloResult<StoreFileUndo> {
    if !paths.root.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    write_toml_with_undo(&paths.lock_file, lock)
}

/// Checks, before a command changes anything, that each store file can be
/// written: a symlinked file must resolve to a regular file, an existing
/// file must be regular, and the directory the atomic rename publishes in
/// must accept a new file. A command that writes several store files calls
/// this first, so an unwritable one stops it with nothing changed.
pub(crate) fn check_store_files_writable(files: &[&Path]) -> DaloResult<()> {
    for path in files {
        let destination = StoreFileDestination::resolve(path)?;
        let write_path = destination.write_path(path);
        let parent = write_path.parent().unwrap_or(Path::new("."));
        // Creating and dropping a temporary file is the same operation the
        // atomic write starts with, so it fails exactly when that would.
        tempfile::NamedTempFile::new_in(parent).map_err(|source| DaloError::IoAt {
            op: "write",
            path: write_path.to_path_buf(),
            source,
        })?;
    }
    Ok(())
}

/// Write the resolved user lock atomically.
pub fn write_user_lock(paths: &StorePaths, lock: &UserLock) -> DaloResult<()> {
    if !paths.root.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    write_toml_atomic(&paths.lock_file, lock)
}

/// Read local approvals.
pub fn read_approvals(paths: &StorePaths) -> DaloResult<ApprovalsFile> {
    if !paths.approvals_file.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    let content = store_io::read_regular_text(&paths.approvals_file)
        .io_context("read", &paths.approvals_file)?;
    let approvals: ApprovalsFile = parse_store_toml(&paths.approvals_file, &content)?;
    if approvals.schema_version != APPROVALS_SCHEMA_VERSION {
        return Err(DaloError::UnsupportedSchema {
            path: paths.approvals_file.clone(),
            version: approvals.schema_version,
            supported: APPROVALS_SCHEMA_VERSION,
        });
    }

    Ok(approvals)
}

/// Read the schema version a persisted file carries *on disk*.
///
/// The `read_*` functions above deliberately return a migrated value, so the
/// number they report is the current version even for a store written years
/// ago. Reporting what still needs migrating therefore has to look at the raw
/// file. A file that is missing, unreadable, or not valid TOML returns `None`;
/// the surrounding diagnostics already cover those cases.
#[must_use]
pub fn persisted_schema_version(path: &Path, field: &str) -> Option<u32> {
    let content = store_io::read_regular_text(path).ok()?;
    let document: toml::Value = toml::from_str(&content).ok()?;
    u32::try_from(document.get(field)?.as_integer()?).ok()
}

/// Slot names of protected-skill records still stored as an absolute path.
///
/// [`read_state`] migrates these to a target slot in memory, so the caller that
/// wants to report the pending migration has to read the raw file.
#[must_use]
pub fn persisted_path_only_protected_skills(path: &Path) -> Vec<String> {
    let Ok(content) = store_io::read_regular_text(path) else {
        return Vec::new();
    };
    let Ok(state) = toml::from_str::<StateFile>(&content) else {
        return Vec::new();
    };
    state
        .protected_skills
        .into_iter()
        .filter(|protected| protected.target_id.is_empty() && protected.path.is_some())
        .map(|protected| protected.slot_name)
        .collect()
}

/// Parse store TOML, attaching the file path to any parser error.
fn parse_store_toml<T: serde::de::DeserializeOwned>(path: &Path, content: &str) -> DaloResult<T> {
    toml::from_str(content).map_err(|error| DaloError::FileParse {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })
}

/// Write local approvals atomically.
pub fn write_approvals(paths: &StorePaths, approvals: &ApprovalsFile) -> DaloResult<()> {
    if !paths.root.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    write_toml_atomic(&paths.approvals_file, approvals)
}

/// Seed both the declarative targets and their cached state in test stores.
#[cfg(test)]
pub(crate) fn write_state_with_declared_targets(
    paths: &StorePaths,
    state: &StateFile,
) -> DaloResult<()> {
    sync_config_targets_from_state(paths, state)?;
    write_state(paths, state)
}

/// Write the store state file like [`write_state`] and return how to undo
/// exactly that write if a later step of the same command fails.
pub(crate) fn write_state_with_undo(
    paths: &StorePaths,
    state: &StateFile,
) -> DaloResult<StoreFileUndo> {
    if !paths.root.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    write_toml_with_undo(&paths.state_file, state)
}

/// Write the store state file atomically.
pub fn write_state(paths: &StorePaths, state: &StateFile) -> DaloResult<()> {
    if !paths.root.exists() {
        return Err(DaloError::StoreNotInitialized {
            path: paths.root.clone(),
        });
    }

    write_toml_atomic(&paths.state_file, state)
}

/// Exclusive store lock guard for mutating commands.
#[derive(Debug)]
pub struct StoreLock {
    _file: fs::File,
}

#[derive(Clone, Copy)]
pub(crate) enum LockHolder {
    RecordPid,
    KernelOnly,
}

/// Shared/exclusive lock for catalog checkout and source-lock operations.
#[derive(Debug)]
pub struct CatalogLock {
    _file: fs::File,
}

impl CatalogLock {
    /// Acquire a shared catalog lock for a read-only check.
    pub fn acquire_shared(paths: &StorePaths) -> DaloResult<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&paths.catalog_lock_file)?;
        file.lock_shared()?;
        Ok(Self { _file: file })
    }

    /// Acquire an exclusive catalog lock for a mutation.
    pub fn acquire_exclusive(paths: &StorePaths) -> DaloResult<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&paths.catalog_lock_file)?;
        file.lock()?;
        Ok(Self { _file: file })
    }
}

/// The interactive retry window of the store lock, about four seconds in
/// total. Core and MCP store locks use this ladder for their respective files.
pub(crate) const STORE_LOCK_RETRY_DELAYS: [Duration; 6] = [
    Duration::from_millis(0),
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

impl StoreLock {
    /// Acquire the store lock with a short interactive retry window.
    pub fn acquire(paths: &StorePaths) -> DaloResult<Self> {
        Self::acquire_with_delays(paths, &STORE_LOCK_RETRY_DELAYS)
    }

    /// Attempt the store lock once without waiting.
    ///
    /// Scheduled synchronization uses this to skip immediately when an
    /// interactive command owns the store.
    pub fn try_acquire(paths: &StorePaths) -> DaloResult<Option<Self>> {
        Self::try_acquire_once(paths)
    }

    fn acquire_with_delays(paths: &StorePaths, delays: &[Duration]) -> DaloResult<Self> {
        Self::acquire_path(&paths.lock_guard_file, delays, LockHolder::RecordPid)
    }

    pub(crate) fn acquire_path(
        path: &Path,
        delays: &[Duration],
        holder: LockHolder,
    ) -> DaloResult<Self> {
        store_io::retry_lock(delays, || Self::try_acquire_path(path, holder))?.ok_or_else(|| {
            DaloError::StoreLocked {
                path: path.to_path_buf(),
            }
        })
    }

    fn try_acquire_once(paths: &StorePaths) -> DaloResult<Option<Self>> {
        Self::try_acquire_path(&paths.lock_guard_file, LockHolder::RecordPid)
    }

    fn try_acquire_path(path: &Path, holder: LockHolder) -> DaloResult<Option<Self>> {
        // The kernel lock on this verified handle is the ownership signal.
        // The stored pid is diagnostic metadata and may be stale.
        let mut file = store_io::open_store_lock(path, true)?;
        if !store_io::try_lock(&file)? {
            return Ok(None);
        }
        if matches!(holder, LockHolder::RecordPid) {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            writeln!(file, "pid={}", std::process::id())?;
            file.flush()?;
        }
        Ok(Some(Self { _file: file }))
    }
}

/// Best-effort diagnostic text written by the current store-lock holder.
#[must_use]
pub fn store_lock_holder(paths: &StorePaths) -> Option<String> {
    use std::io::Read;
    let file = store_io::open_store_lock(&paths.lock_guard_file, false).ok()?;
    let mut holder = String::new();
    file.take(128).read_to_string(&mut holder).ok()?;
    let holder = holder.trim();
    (!holder.is_empty()).then(|| holder.to_owned())
}

fn ensure_dir(path: &Path, dry_run: bool) -> DaloResult<InitOperation> {
    let status = if path.exists() {
        if !path.is_dir() {
            return Err(DaloError::InvalidStorePath {
                path: path.to_path_buf(),
                reason: "expected a directory".to_owned(),
            });
        }
        InitOperationStatus::Existing
    } else if dry_run {
        InitOperationStatus::Planned
    } else {
        fs::create_dir_all(path)?;
        InitOperationStatus::Created
    };

    Ok(InitOperation {
        action: InitOperationAction::CreateDir,
        path: path.to_path_buf(),
        status,
    })
}

fn ensure_toml_file<T>(path: &Path, value: &T, dry_run: bool) -> DaloResult<InitOperation>
where
    T: Serialize,
{
    let status = if path.exists() {
        if !path.is_file() {
            return Err(DaloError::InvalidStorePath {
                path: path.to_path_buf(),
                reason: "expected a file".to_owned(),
            });
        }
        InitOperationStatus::Existing
    } else if dry_run {
        InitOperationStatus::Planned
    } else {
        write_toml_atomic(path, value)?;
        InitOperationStatus::Created
    };

    Ok(InitOperation {
        action: InitOperationAction::WriteFile,
        path: path.to_path_buf(),
        status,
    })
}

fn ensure_state_file(paths: &StorePaths, dry_run: bool) -> DaloResult<InitOperation> {
    let status = if paths.state_file.exists() {
        if !paths.state_file.is_file() {
            return Err(DaloError::InvalidStorePath {
                path: paths.state_file.clone(),
                reason: "expected a file".to_owned(),
            });
        }
        match read_state(paths) {
            Ok(_) => InitOperationStatus::Existing,
            Err(DaloError::CorruptState { .. }) if dry_run => InitOperationStatus::Planned,
            Err(DaloError::CorruptState { .. }) => {
                backup_corrupt_file(&paths.state_file)?;
                write_toml_atomic(&paths.state_file, &StateFile::empty())?;
                InitOperationStatus::Repaired
            }
            Err(error) => return Err(error),
        }
    } else if dry_run {
        InitOperationStatus::Planned
    } else {
        write_toml_atomic(&paths.state_file, &StateFile::empty())?;
        InitOperationStatus::Created
    };

    Ok(InitOperation {
        action: InitOperationAction::WriteFile,
        path: paths.state_file.clone(),
        status,
    })
}

pub(crate) fn backup_corrupt_file(path: &Path) -> DaloResult<PathBuf> {
    let Some(parent) = path.parent() else {
        return Err(DaloError::InvalidStorePath {
            path: path.to_path_buf(),
            reason: "file has no parent directory".to_owned(),
        });
    };
    let Some(file_name) = path.file_name() else {
        return Err(DaloError::InvalidStorePath {
            path: path.to_path_buf(),
            reason: "file has no file name".to_owned(),
        });
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let mut backup_name = file_name.to_os_string();
    backup_name.push(format!(
        ".corrupt-{}-{}",
        stamp.as_secs(),
        stamp.subsec_nanos()
    ));
    let backup_path = parent.join(backup_name);
    fs::rename(path, &backup_path)?;
    sync_directory(parent)?;
    Ok(backup_path)
}

fn ensure_git_repo(path: &Path, dry_run: bool) -> DaloResult<InitOperation> {
    let git_dir = path.join(".git");
    let status = if git_dir.exists() {
        InitOperationStatus::Existing
    } else if dry_run {
        InitOperationStatus::Planned
    } else {
        git::init_repo(path)?;
        InitOperationStatus::Created
    };

    Ok(InitOperation {
        action: InitOperationAction::GitInit,
        path: path.to_path_buf(),
        status,
    })
}

pub(crate) fn write_toml_atomic<T>(path: &Path, value: &T) -> DaloResult<()>
where
    T: Serialize,
{
    if path.parent().is_none() {
        return Err(DaloError::InvalidStorePath {
            path: path.to_path_buf(),
            reason: "file has no parent directory".to_owned(),
        });
    }

    let content = toml::to_string_pretty(value)?;
    write_store_file(path, content.as_bytes(), || {})
}

/// Writes `bytes` to a store file atomically. `before_recheck` runs right
/// before the final checks that guard the rename; tests use it to change
/// the entry in between.
fn write_store_file(path: &Path, bytes: &[u8], before_recheck: impl FnOnce()) -> DaloResult<()> {
    // Resolve and inspect the entry before reading it: a FIFO would block
    // the read, and a link is followed only once, here.
    let destination = StoreFileDestination::resolve(path)?;
    if destination.existing.as_deref() == Some(bytes) {
        return Ok(());
    }
    write_resolved_store_file(path, &destination, bytes, before_recheck)
}

/// Writes a store TOML file like [`write_toml_atomic`] and returns how to
/// undo exactly that write.
fn write_toml_with_undo<T>(path: &Path, value: &T) -> DaloResult<StoreFileUndo>
where
    T: Serialize,
{
    let original = StoreFileDestination::resolve(path)?.existing;
    let written = toml::to_string_pretty(value)?.into_bytes();
    write_toml_atomic(path, value)?;
    Ok(StoreFileUndo {
        path: path.to_path_buf(),
        original,
        written,
    })
}

/// Undoes one store file write when a later step of the same command fails.
#[derive(Debug)]
pub(crate) struct StoreFileUndo {
    path: PathBuf,
    original: Option<Vec<u8>>,
    written: Vec<u8>,
}

impl StoreFileUndo {
    /// Puts the original bytes back, through a symlinked store file to the
    /// file it resolves to, unless the file changed since it was written.
    pub(crate) fn restore(self) -> DaloResult<()> {
        let Some(original) = self.original else {
            return Err(DaloError::StateError {
                reason: format!(
                    "`{}` did not exist before this command; check it by hand",
                    self.path.display()
                ),
            });
        };
        restore_store_file(&self.path, &original, &self.written)
    }
}

/// Restores a store file to `original` after this command wrote `written`
/// to it.
///
/// The file is read without blocking and, when it is a symlink, written
/// through to the regular file it resolves to, exactly like a normal store
/// write: the link itself is never replaced. A file that holds neither
/// `original` nor `written` changed meanwhile and is left as it is.
pub(crate) fn restore_store_file(path: &Path, original: &[u8], written: &[u8]) -> DaloResult<()> {
    let destination = StoreFileDestination::resolve(path)?;
    match destination.existing.as_deref() {
        Some(current) if current == original => Ok(()),
        Some(current) if current == written => {
            write_resolved_store_file(path, &destination, original, || {})
        }
        _ => Err(DaloError::StateError {
            reason: format!(
                "`{}` changed while Dalo was undoing its write; it was left as it is",
                path.display()
            ),
        }),
    }
}

fn write_resolved_store_file(
    path: &Path,
    destination: &StoreFileDestination,
    bytes: &[u8],
    before_recheck: impl FnOnce(),
) -> DaloResult<()> {
    let write_path = destination.write_path(path).to_path_buf();
    store_io::write_atomic(
        &write_path,
        bytes,
        None,
        Persist::Replace,
        // The rename replaces the entry at `write_path` itself and never
        // follows a link, so a changed entry is refused right before it.
        |_| {
            before_recheck();
            destination.recheck(path)
        },
        |source| DaloError::IoAt {
            op: "write",
            path: write_path.clone(),
            source,
        },
    )??;
    Ok(())
}

/// Where a store write lands, resolved once before the existing content is
/// read.
///
/// A regular store file, or a missing one, is replaced at its own path. A
/// store file symlinked into, for example, a dotfiles repository is written
/// through: the regular file the link resolves to is replaced in its own
/// directory and the link stays. A dangling link, or one that resolves to a
/// directory, a FIFO or another special file, is refused, as is any other
/// special file at the store path.
struct StoreFileDestination {
    /// The resolved regular file behind a symlinked store file.
    link: Option<LinkedStoreFile>,
    /// The current content, when it could be read.
    existing: Option<Vec<u8>>,
}

struct LinkedStoreFile {
    /// The canonical path of the link's final target.
    target: PathBuf,
    /// Device and inode of that target when it was resolved and read.
    identity: (u64, u64),
}

impl StoreFileDestination {
    fn resolve(path: &Path) -> DaloResult<Self> {
        use std::os::unix::fs::MetadataExt;

        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    link: None,
                    existing: None,
                });
            }
            Err(error) => {
                return Err(DaloError::IoAt {
                    op: "inspect",
                    path: path.to_path_buf(),
                    source: error,
                });
            }
        };
        if metadata.file_type().is_symlink() {
            let target = fs::canonicalize(path).map_err(|error| DaloError::InvalidStorePath {
                path: path.to_path_buf(),
                reason: format!(
                    "store file is a symlink whose target cannot be resolved ({error}); restore the file it points at or replace the link with a regular file"
                ),
            })?;
            let target_metadata = fs::symlink_metadata(&target)
                .ok()
                .filter(fs::Metadata::is_file)
                .ok_or_else(|| DaloError::InvalidStorePath {
                    path: path.to_path_buf(),
                    reason: format!(
                        "store file is a symlink to `{}`, which is not a regular file",
                        target.display()
                    ),
                })?;
            let identity = (target_metadata.dev(), target_metadata.ino());
            let existing = match read_store_file_no_follow(&target) {
                Ok((bytes, read_identity)) if read_identity == identity => Some(bytes),
                Ok(_) => return Err(Self::changed(path, &target)),
                Err(_) => None,
            };
            return Ok(Self {
                link: Some(LinkedStoreFile { target, identity }),
                existing,
            });
        }
        if !metadata.is_file() {
            return Err(not_regular_store_file(path));
        }
        Ok(Self {
            link: None,
            existing: read_store_file_no_follow(path).ok().map(|(bytes, _)| bytes),
        })
    }

    /// The path the atomic rename replaces.
    fn write_path<'a>(&'a self, path: &'a Path) -> &'a Path {
        self.link.as_ref().map_or(path, |link| &link.target)
    }

    /// Checks right before the rename that the store entry is still what
    /// [`Self::resolve`] found, so nothing swapped in meanwhile is written.
    fn recheck(&self, path: &Path) -> DaloResult<()> {
        use std::os::unix::fs::MetadataExt;

        let Some(link) = &self.link else {
            // A regular or missing store file: the rename replaces the entry
            // itself, but refuses a link or special file created meanwhile.
            return match fs::symlink_metadata(path) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    Err(DaloError::InvalidStorePath {
                        path: path.to_path_buf(),
                        reason: "store file was replaced by a symlink while Dalo was writing it; nothing was written".to_owned(),
                    })
                }
                Ok(metadata) if !metadata.is_file() => Err(not_regular_store_file(path)),
                Ok(_) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(DaloError::IoAt {
                    op: "inspect",
                    path: path.to_path_buf(),
                    source: error,
                }),
            };
        };
        let same_target = fs::symlink_metadata(path)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
            && fs::canonicalize(path).is_ok_and(|resolved| resolved == link.target)
            && fs::symlink_metadata(&link.target).is_ok_and(|metadata| {
                metadata.is_file() && (metadata.dev(), metadata.ino()) == link.identity
            });
        if same_target {
            Ok(())
        } else {
            Err(Self::changed(path, &link.target))
        }
    }

    fn changed(path: &Path, target: &Path) -> DaloError {
        DaloError::InvalidStorePath {
            path: path.to_path_buf(),
            reason: format!(
                "store file link no longer resolves to the file `{}` Dalo read; it changed while Dalo was writing it, so nothing was written",
                target.display()
            ),
        }
    }
}

fn not_regular_store_file(path: &Path) -> DaloError {
    DaloError::InvalidStorePath {
        path: path.to_path_buf(),
        reason: "store file is not a regular file".to_owned(),
    }
}

/// Reads a store file without following a final symlink and without
/// blocking on a FIFO, re-checking the type through the open handle, and
/// returns its device and inode with the content.
fn read_store_file_no_follow(path: &Path) -> std::io::Result<(Vec<u8>, (u64, u64))> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;

    let mut options = fs::OpenOptions::new();
    options.read(true);
    store_io::no_follow(&mut options, true);
    let mut file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::other("store file is not a regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((bytes, (metadata.dev(), metadata.ino())))
}

fn validate_store_path(path: &Path) -> DaloResult<()> {
    if path.as_os_str().is_empty() {
        return Err(DaloError::InvalidStorePath {
            path: path.to_path_buf(),
            reason: "path is empty".to_owned(),
        });
    }

    Ok(())
}

/// Expand a leading `~` in a user-provided path.
pub fn expand_user_path(path: &Path) -> DaloResult<PathBuf> {
    expand_home(path, home_dir)
}

pub(crate) fn expand_home<E>(
    path: &Path,
    home: impl FnOnce() -> Result<PathBuf, E>,
) -> Result<PathBuf, E> {
    match path.strip_prefix("~") {
        Ok(rest) if rest.as_os_str().is_empty() => home(),
        Ok(rest) => Ok(home()?.join(rest)),
        Err(_) => Ok(path.to_path_buf()),
    }
}

fn home_dir() -> DaloResult<PathBuf> {
    home_dir_from(env::var_os("HOME").as_deref())
}

pub(crate) fn home_dir_from(home: Option<&OsStr>) -> DaloResult<PathBuf> {
    home.filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| DaloError::StorePath {
            reason: "HOME is not set and no explicit store path was provided".to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_lock_should_refuse_non_regular_paths_and_foreign_owners() {
        use std::os::unix::fs::MetadataExt;

        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().to_path_buf());
        let foreign = temp.path().join("foreign");
        fs::write(&foreign, b"preserve").unwrap();
        std::os::unix::fs::symlink(&foreign, &paths.lock_guard_file).unwrap();
        assert!(matches!(
            StoreLock::try_acquire(&paths),
            Err(DaloError::UnsafeStoreLock {
                reason: "expected a regular file",
                ..
            })
        ));
        assert_eq!(fs::read(&foreign).unwrap(), b"preserve");
        fs::remove_file(&paths.lock_guard_file).unwrap();
        fs::create_dir(&paths.lock_guard_file).unwrap();
        assert!(matches!(
            StoreLock::try_acquire(&paths),
            Err(DaloError::UnsafeStoreLock {
                reason: "expected a regular file",
                ..
            })
        ));

        let metadata = fs::metadata(&foreign).unwrap();
        let other_uid = metadata.uid().wrapping_add(1);
        assert!(matches!(
            store_io::verify_store_lock(&foreign, &metadata, other_uid),
            Err(DaloError::UnsafeStoreLock {
                reason: "file is owned by another user",
                ..
            })
        ));
        assert_eq!(fs::read(&foreign).unwrap(), b"preserve");
    }

    #[test]
    fn store_lock_should_create_a_private_file_and_record_the_holder() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().to_path_buf());
        let _lock = StoreLock::acquire(&paths).unwrap();
        let mode = fs::metadata(&paths.lock_guard_file)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            store_lock_holder(&paths),
            Some(format!("pid={}", std::process::id()))
        );
    }

    #[test]
    fn store_lock_should_refuse_a_hard_link_without_truncating_the_file() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().to_path_buf());
        let unrelated = temp.path().join("unrelated");
        fs::write(&unrelated, b"preserve").unwrap();
        fs::hard_link(&unrelated, &paths.lock_guard_file).unwrap();
        assert!(matches!(
            StoreLock::try_acquire(&paths),
            Err(DaloError::UnsafeStoreLock {
                reason: "expected a file with one hard link",
                ..
            })
        ));
        assert_eq!(fs::read(unrelated).unwrap(), b"preserve");
    }

    #[test]
    fn home_dir_should_reject_an_empty_home() {
        assert!(matches!(
            home_dir_from(Some(OsStr::new(""))),
            Err(DaloError::StorePath { .. })
        ));
    }

    #[test]
    fn init_store_should_create_expected_layout() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");

        let report = init_store(store_root.clone(), false).expect("init should succeed");

        assert_eq!(report.store, store_root);
        assert!(
            report
                .operations
                .iter()
                .all(|operation| { matches!(operation.status, InitOperationStatus::Created) })
        );
        assert!(store_root.join("config.toml").is_file());
        assert!(store_root.join("lock.toml").is_file());
        assert!(store_root.join("state.toml").is_file());
        assert!(store_root.join("approvals.toml").is_file());
        assert!(store_root.join("local/.git").is_dir());
        assert!(store_root.join("local/skills").is_dir());
        assert!(store_root.join("local/instructions").is_dir());
        assert!(store_root.join("local/agents").is_dir());
        assert!(store_root.join("sources").is_dir());
    }

    #[test]
    fn init_store_should_not_write_during_dry_run() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");

        let report = init_store(store_root.clone(), true).expect("dry-run should succeed");

        assert!(report.dry_run);
        assert!(
            report
                .operations
                .iter()
                .all(|operation| { matches!(operation.status, InitOperationStatus::Planned) })
        );
        assert!(!store_root.exists());
    }

    #[test]
    fn init_store_should_be_idempotent() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");

        init_store(store_root.clone(), false).expect("first init should succeed");
        let report = init_store(store_root, false).expect("second init should succeed");

        assert!(
            report
                .operations
                .iter()
                .all(|operation| { matches!(operation.status, InitOperationStatus::Existing) })
        );
    }

    #[test]
    fn read_state_should_rebuild_materialization_dirs_when_missing() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let mut state = read_state(&paths).expect("state should be readable");
        // Simulate a state written before `materialization_dirs` existed: a linked
        // target but no materialization dirs.
        state.targets = vec![TargetState {
            id: "generic".to_owned(),
            path: PathBuf::from("/target"),
            canonical_path: PathBuf::from("/target"),
            enabled: true,
            extra: Default::default(),
        }];
        state.materialization_dirs = Vec::new();
        write_state_with_declared_targets(&paths, &state).expect("state should be written");

        let loaded = read_state(&paths).expect("state should reload");

        assert_eq!(loaded.materialization_dirs.len(), 1);
    }

    #[test]
    fn read_state_should_fail_when_store_is_not_initialized() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let paths = StorePaths::new(temp_dir.path().join("missing-store"));

        let error = read_state(&paths).expect_err("read should fail on uninitialized store");

        assert!(matches!(error, DaloError::StoreNotInitialized { .. }));
    }

    #[test]
    fn write_state_should_fail_when_store_root_is_absent() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let paths = StorePaths::new(temp_dir.path().join("missing-store"));

        let error = write_state(&paths, &StateFile::empty())
            .expect_err("write should fail when the store root is absent");

        assert!(matches!(error, DaloError::StoreNotInitialized { .. }));
    }

    #[test]
    fn read_state_should_report_actionable_corrupt_state() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        fs::write(&paths.state_file, "schema_version = ").expect("state should be corrupted");

        let error = read_state(&paths).expect_err("corrupt state should fail");

        assert!(matches!(error, DaloError::CorruptState { .. }));
        assert!(error.to_string().contains("run `dalo init`"));
    }

    #[test]
    fn read_state_should_tolerate_unknown_top_level_fields() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root.clone());
        let mut content =
            fs::read_to_string(&paths.state_file).expect("state should be readable as text");
        content.push_str("\nfuture_additive_field = \"preserved by newer dalo\"\n");
        fs::write(&paths.state_file, &content).expect("future state should be written");

        let state = read_state(&paths).expect("unknown additive field should be tolerated");
        write_state(&paths, &state).expect("unknown additive field should survive a rewrite");
        let rewritten =
            fs::read_to_string(&paths.state_file).expect("rewritten state should be readable");
        let report = init_store(store_root, false).expect("init should not repair future state");

        assert_eq!(state.schema_version, STATE_SCHEMA_VERSION);
        assert!(report.operations.iter().any(|operation| {
            operation.path == paths.state_file && operation.status == InitOperationStatus::Existing
        }));
        assert!(rewritten.contains("future_additive_field = \"preserved by newer dalo\""));
    }

    #[test]
    fn read_state_should_tolerate_unknown_nested_fields() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let target = temp_dir.path().join("target");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let mut state = StateFile::empty();
        state.targets.push(TargetState {
            id: "generic".to_owned(),
            path: target.clone(),
            canonical_path: target,
            enabled: true,
            extra: Default::default(),
        });
        state
            .rebuild_materialization_dirs()
            .expect("materialization directories should rebuild");
        write_state_with_declared_targets(&paths, &state).expect("state should be written");
        let content = fs::read_to_string(&paths.state_file)
            .expect("state should be readable")
            .replace(
                "enabled = true",
                "enabled = true\nfuture_target_field = \"newer dalo metadata\"",
            );
        fs::write(&paths.state_file, content).expect("future nested field should be written");

        let parsed = read_state(&paths).expect("unknown nested field should be tolerated");
        write_state(&paths, &parsed).expect("unknown nested field should survive a rewrite");
        let rewritten =
            fs::read_to_string(&paths.state_file).expect("rewritten state should be readable");

        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].id, "generic");
        assert!(rewritten.contains("future_target_field = \"newer dalo metadata\""));
    }

    #[test]
    fn rebuild_materialization_dirs_should_preserve_extra_fields_when_target_moves() {
        let mut state = StateFile::empty();
        state.targets.push(TargetState {
            id: "generic".to_owned(),
            path: PathBuf::from("/old-target"),
            canonical_path: PathBuf::from("/old-target"),
            enabled: true,
            extra: Default::default(),
        });
        state
            .rebuild_materialization_dirs()
            .expect("materialization directories should rebuild");
        state.materialization_dirs[0].extra.insert(
            "future_directory_field".to_owned(),
            toml::Value::String("newer dalo metadata".to_owned()),
        );
        state.targets[0].path = PathBuf::from("/new-target");
        state.targets[0].canonical_path = PathBuf::from("/new-target");

        state
            .rebuild_materialization_dirs()
            .expect("moved materialization directory should rebuild");

        assert_eq!(state.materialization_dirs[0].path, Path::new("/new-target"));
        assert_eq!(
            state.materialization_dirs[0]
                .extra
                .get("future_directory_field"),
            Some(&toml::Value::String("newer dalo metadata".to_owned()))
        );
    }

    #[test]
    fn rebuild_materialization_dirs_should_reject_conflicting_extra_fields() {
        let mut state = StateFile::empty();
        state.targets = vec![
            TargetState {
                id: "first".to_owned(),
                path: PathBuf::from("/first"),
                canonical_path: PathBuf::from("/first"),
                enabled: true,
                extra: Default::default(),
            },
            TargetState {
                id: "second".to_owned(),
                path: PathBuf::from("/second"),
                canonical_path: PathBuf::from("/second"),
                enabled: true,
                extra: Default::default(),
            },
        ];
        state
            .rebuild_materialization_dirs()
            .expect("separate materialization directories should rebuild");
        state.materialization_dirs[0].extra.insert(
            "future_directory_field".to_owned(),
            toml::Value::String("first value".to_owned()),
        );
        state.materialization_dirs[1].extra.insert(
            "future_directory_field".to_owned(),
            toml::Value::String("second value".to_owned()),
        );
        let previous_dirs = state.materialization_dirs.clone();
        state.targets[1].path = PathBuf::from("/first");
        state.targets[1].canonical_path = PathBuf::from("/first");

        let error = state
            .rebuild_materialization_dirs()
            .expect_err("conflicting opaque metadata should block a lossy merge");

        assert!(matches!(
            error,
            DaloError::StateMetadataConflict { path, field }
                if path == Path::new("/first") && field == "future_directory_field"
        ));
        assert_eq!(state.materialization_dirs, previous_dirs);
    }

    #[test]
    fn read_state_should_migrate_legacy_protected_path_to_target_slot() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let target = temp_dir.path().join("target");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let mut state = StateFile::empty();
        state.targets.push(TargetState {
            id: "generic".to_owned(),
            path: target.clone(),
            canonical_path: target.clone(),
            enabled: true,
            extra: Default::default(),
        });
        state
            .rebuild_materialization_dirs()
            .expect("materialization directories should rebuild");
        state.protected_skills.push(ProtectedSkillState {
            target_id: String::new(),
            slot_name: "review".to_owned(),
            path: Some(target.join("review")),
            extra: Default::default(),
        });
        write_state_with_declared_targets(&paths, &state).expect("legacy state should be written");

        let migrated = read_state(&paths).expect("legacy protection should migrate");

        assert_eq!(migrated.protected_skills.len(), 1);
        assert_eq!(migrated.protected_skills[0].target_id, "generic");
        assert_eq!(migrated.protected_skills[0].slot_name, "review");
        assert!(migrated.protected_skills[0].path.is_none());
    }

    #[test]
    fn init_store_should_repair_corrupt_state_file() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root.clone());
        fs::write(&paths.state_file, "schema_version = ").expect("state should be corrupted");

        let report = init_store(store_root.clone(), false).expect("init should repair state");

        assert!(report.operations.iter().any(|operation| {
            operation.path == paths.state_file && operation.status == InitOperationStatus::Repaired
        }));
        assert_eq!(
            read_state(&paths).expect("repaired state should parse"),
            StateFile::empty()
        );
        let backups = fs::read_dir(&store_root)
            .expect("store dir should be readable")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("state.toml.corrupt-")
            })
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(backups[0].path()).expect("backup should be readable"),
            "schema_version = "
        );
    }

    #[test]
    fn read_config_should_reject_duplicate_source_ids() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        fs::write(
            &paths.config_file,
            "version = 1\n\n[settings]\nautosync = false\n\n\
             [[sources]]\nid = \"company\"\nkind = \"team\"\npath = \"a\"\npriority = 10\nenabled = true\ntrusted = true\n\n\
             [[sources]]\nid = \"company\"\nkind = \"team\"\npath = \"b\"\npriority = 20\nenabled = true\ntrusted = true\n",
        )
        .expect("config should be overwritten");

        let error = read_config(&paths).expect_err("duplicate source ids should be rejected");

        assert!(matches!(error, DaloError::FileParse { .. }));
    }

    #[test]
    fn read_config_should_reject_unknown_fields() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        fs::write(
            &paths.config_file,
            "version = 1\n\n[settings]\nautosync = false\n\n\
             [[sources]]\nid = \"company\"\nkind = \"team\"\npath = \"a\"\npriority = 10\nenabled = true\ntrusted = true\nseleciton = []\n",
        )
        .expect("config should be overwritten");

        let error = read_config(&paths).expect_err("unknown fields should be rejected");

        assert!(matches!(error, DaloError::FileParse { .. }));
        assert!(error.to_string().contains("unknown field"));
        assert!(error.to_string().contains("seleciton"));
    }

    #[test]
    fn read_store_files_should_reject_truncated_toml() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);

        fs::write(&paths.config_file, "version = ").expect("config should be truncated");
        let config_error = read_config(&paths).expect_err("truncated config should fail");
        assert!(matches!(config_error, DaloError::FileParse { .. }));

        fs::write(&paths.lock_file, "schema_version = ").expect("lock should be truncated");
        let lock_error = read_user_lock(&paths).expect_err("truncated lock should fail");
        assert!(matches!(lock_error, DaloError::FileParse { .. }));

        fs::write(&paths.approvals_file, "schema_version = ")
            .expect("approvals should be truncated");
        let approvals_error = read_approvals(&paths).expect_err("truncated approvals should fail");
        assert!(matches!(approvals_error, DaloError::FileParse { .. }));
    }

    #[test]
    fn init_store_should_not_clobber_corrupt_config_lock_or_approvals() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root.clone());
        fs::write(&paths.config_file, "version = ").expect("config should be truncated");
        fs::write(&paths.lock_file, "schema_version = ").expect("lock should be truncated");
        fs::write(&paths.approvals_file, "schema_version = ")
            .expect("approvals should be truncated");

        let report =
            init_store(store_root, false).expect("init should leave non-state TOML files alone");

        assert_eq!(report.validation_warnings.len(), 3);
        assert!(
            report
                .validation_warnings
                .iter()
                .any(|warning| warning.path == paths.config_file)
        );
        assert!(
            report
                .validation_warnings
                .iter()
                .any(|warning| warning.path == paths.lock_file)
        );
        assert!(
            report
                .validation_warnings
                .iter()
                .any(|warning| warning.path == paths.approvals_file)
        );

        assert_eq!(
            fs::read_to_string(&paths.config_file).expect("config should be readable"),
            "version = "
        );
        assert_eq!(
            fs::read_to_string(&paths.lock_file).expect("lock should be readable"),
            "schema_version = "
        );
        assert_eq!(
            fs::read_to_string(&paths.approvals_file).expect("approvals should be readable"),
            "schema_version = "
        );
    }

    #[test]
    fn read_user_lock_should_reject_unsupported_schema_version() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        fs::write(&paths.lock_file, "schema_version = 999\n").expect("lock should be overwritten");

        let error = read_user_lock(&paths).expect_err("read should reject the unsupported schema");

        assert!(matches!(error, DaloError::UnsupportedSchema { .. }));
    }

    #[test]
    fn read_user_lock_should_migrate_version_two_plugin_lock_in_memory() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        fs::write(
            &paths.lock_file,
            "schema_version = 2\n\n[[plugins]]\nsource_ref = \"local:demo\"\nslot_name = \"demo\"\npackage_hash = \"package\"\nclosure_hash = \"closure\"\norigins = []\npolicies = []\nstate = \"selected\"\nmembers = []\nblocking_reasons = []\n",
        )
        .expect("version two lock should be written");

        let lock = read_user_lock(&paths).expect("version two lock should migrate");

        assert_eq!(lock.schema_version, USER_LOCK_SCHEMA_VERSION);
        assert_eq!(lock.plugins.len(), 1);
        assert!(lock.plugins[0].dependencies.is_empty());
    }

    #[test]
    fn read_state_should_reject_unsupported_schema_version() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        // Write a structurally valid state document with a future schema version
        // so the schema check (not a parse error) is what rejects the file.
        let mut state = StateFile::empty();
        state.schema_version = 999;
        write_state(&paths, &state).expect("state should be overwritten");

        let error = read_state(&paths).expect_err("read should reject the unsupported schema");

        assert!(matches!(error, DaloError::UnsupportedSchema { .. }));
    }

    #[test]
    fn read_approvals_should_reject_unsupported_schema_version() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        // Write a structurally valid approvals document with a future schema
        // version so the schema check is what rejects the file, not parsing.
        let mut approvals = ApprovalsFile::empty();
        approvals.schema_version = 999;
        write_approvals(&paths, &approvals).expect("approvals should be overwritten");

        let error = read_approvals(&paths).expect_err("read should reject the unsupported schema");

        assert!(matches!(error, DaloError::UnsupportedSchema { .. }));
    }

    #[test]
    fn read_config_should_reject_unsupported_schema_version() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let root = temp_dir.path().join("store");
        init_store(root.clone(), false).expect("store should initialize");
        let paths = StorePaths::new(root);
        let mut config = read_config(&paths).expect("config should be readable");
        config.version = 999;
        write_config(&paths, &config).expect("config should be writable");

        assert!(matches!(
            read_config(&paths),
            Err(DaloError::UnsupportedSchema { version: 999, .. })
        ));
    }

    #[test]
    fn init_store_should_reject_empty_store_path() {
        let error =
            init_store(PathBuf::new(), false).expect_err("init should reject an empty path");

        assert!(matches!(error, DaloError::InvalidStorePath { .. }));
    }

    #[test]
    fn expand_user_path_should_not_lossily_rewrite_non_utf8_paths() {
        use std::os::unix::ffi::OsStringExt;

        let non_utf8 = PathBuf::from(OsString::from_vec(vec![0xff, b's', b't', b'o', b'r', b'e']));

        assert_eq!(
            expand_user_path(&non_utf8).expect("path should pass through"),
            non_utf8
        );
    }

    #[test]
    fn store_lock_should_fail_when_already_held() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let _lock = StoreLock::acquire(&paths).expect("first lock should be acquired");

        let error = StoreLock::acquire_with_delays(&paths, &[Duration::from_millis(0)])
            .expect_err("second lock should fail");

        assert!(matches!(error, DaloError::StoreLocked { .. }));
    }

    #[test]
    fn store_lock_try_acquire_should_return_immediately_when_held() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let paths = StorePaths::new(temp_dir.path().to_path_buf());
        fs::create_dir_all(&paths.root).expect("store root should exist");
        let _lock = StoreLock::acquire(&paths).expect("first lock should be acquired");

        let started = std::time::Instant::now();
        let second = StoreLock::try_acquire(&paths).expect("try acquire should not error");
        assert!(second.is_none());
        assert!(started.elapsed() < Duration::from_millis(50));
        assert!(store_lock_holder(&paths).is_some_and(|holder| holder.starts_with("pid=")));
    }

    #[test]
    fn store_lock_should_release_on_drop() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        let lock = StoreLock::acquire(&paths).expect("first lock should be acquired");
        drop(lock);

        // The first attempt still runs with no delay, so a guard that releases
        // its advisory lock synchronously is proven to do so. The remaining
        // attempts, at most two seconds in total, only cover kernels that
        // publish the release asynchronously, which macOS has been observed to
        // do.
        let reacquired = StoreLock::acquire_with_delays(
            &paths,
            &[
                Duration::from_millis(0),
                Duration::from_millis(50),
                Duration::from_millis(200),
                Duration::from_millis(750),
                Duration::from_secs(1),
            ],
        )
        .expect("the dropped guard should release the store lock");

        assert!(paths.lock_guard_file.is_file());
        // Re-acquiring is only meaningful if the new guard really owns the
        // lock, so prove that it excludes another attempt.
        assert!(
            StoreLock::try_acquire(&paths)
                .expect("try acquire should not error")
                .is_none()
        );
        drop(reacquired);
    }

    #[test]
    fn store_lock_should_ignore_stale_pid_metadata_when_file_is_unlocked() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root);
        fs::write(
            &paths.lock_guard_file,
            format!("pid={}\n", std::process::id()),
        )
        .expect("stale lock metadata should be written");

        let _lock = StoreLock::acquire_with_delays(&paths, &[Duration::from_millis(0)])
            .expect("unlocked stale metadata should not block acquisition");

        assert!(paths.lock_guard_file.is_file());
    }

    #[test]
    fn store_lock_should_grant_to_exactly_one_thread_for_unlocked_stale_file() {
        use std::sync::Arc;
        use std::sync::Barrier;

        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        init_store(store_root.clone(), false).expect("init should succeed");
        let paths = Arc::new(StorePaths::new(store_root));
        fs::write(&paths.lock_guard_file, "pid=2147480000\n")
            .expect("stale lock metadata should be written");
        // A single zero delay means neither thread retries: each makes exactly one
        // attempt against an unlocked stale file, so exactly one must win and the
        // other must observe `StoreLocked`.
        let delays = Arc::new([Duration::from_millis(0)]);
        let barrier = Arc::new(Barrier::new(2));

        // Both threads must be spawned before either is joined so they actually
        // contend; an explicit Vec keeps the spawn-all-then-join-all ordering and
        // holds every acquired guard alive until the loser makes its single attempt.
        let mut handles = Vec::new();
        for _ in 0..2 {
            let paths = Arc::clone(&paths);
            let delays = Arc::clone(&delays);
            let barrier = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                barrier.wait();
                StoreLock::acquire_with_delays(&paths, delays.as_ref())
            }));
        }
        let mut outcomes = Vec::new();
        for handle in handles {
            outcomes.push(handle.join().expect("thread should not panic"));
        }
        let successes = outcomes.iter().filter(|outcome| outcome.is_ok()).count();

        assert_eq!(successes, 1);
    }

    #[test]
    fn dalo_command_should_only_prefix_nondefault_stores() {
        let default_store = resolve_store_path(None).expect("default store should resolve");
        let custom_store = Path::new("/tmp/dalo user's store");

        assert_eq!(dalo_command(&default_store, "sync"), "dalo sync");
        assert_eq!(
            dalo_command(custom_store, "sync"),
            "dalo --store '/tmp/dalo user'\"'\"'s store' sync"
        );
    }

    #[test]
    fn contextualize_dalo_commands_should_preserve_prose_paths_and_explicit_flags() {
        let custom_store = Path::new("/tmp/custom store");
        let message = "dalo store is unavailable at `/tmp/dalo sync`; run `dalo sync` or `dalo --store '/tmp/old' init`";

        assert_eq!(
            contextualize_dalo_commands(custom_store, message),
            "dalo store is unavailable at `/tmp/dalo sync`; run `dalo --store '/tmp/custom store' sync` or `dalo --store '/tmp/old' init`"
        );
    }

    #[test]
    fn contextualize_dalo_commands_should_add_the_store_to_mcp_commands() {
        let custom_store = Path::new("/tmp/custom store");
        let message = "the store at /tmp/custom store/mcp is not initialized; run `dalo mcp init`";

        assert_eq!(
            contextualize_dalo_commands(custom_store, message),
            "the store at /tmp/custom store/mcp is not initialized; run `dalo --store '/tmp/custom store' mcp init`"
        );
    }

    #[test]
    fn command_scope_should_detect_project_store_and_rewrite_sync_to_install() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("my project");
        let project_store = project.join(".dalo");
        fs::create_dir_all(&project_store).unwrap();
        fs::write(
            project.join(crate::project::MANIFEST),
            "schema_version = 1\ntargets = [\"codex\"]\n",
        )
        .unwrap();
        fs::write(project_store.join("project-owner"), "dalo-project-v1\n").unwrap();

        let scope = CommandScope::for_store(&project_store);
        assert_eq!(
            scope,
            CommandScope::Project {
                project_root: project.clone(),
            }
        );
        let expected_prefix = format!("dalo --project {} ", shell_quote_path(&project));
        assert_eq!(
            dalo_command(&project_store, "sync"),
            format!("{expected_prefix}install")
        );
        assert_eq!(
            dalo_command(&project_store, "sync --check"),
            format!("{expected_prefix}install")
        );
        assert_eq!(
            dalo_command(&project_store, "init"),
            format!("{expected_prefix}install")
        );
        assert_eq!(
            dalo_command(&project_store, "approve skill shared:review"),
            format!("{expected_prefix}approve skill shared:review")
        );
        assert_eq!(
            contextualize_dalo_commands(&project_store, "run `dalo sync` then `dalo status`"),
            format!("run `{expected_prefix}install` then `{expected_prefix}status`")
        );
    }

    #[test]
    fn read_config_should_reject_foreign_source_paths_and_case_collisions() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("store-a");
        let copy = temp.path().join("store-b");
        init_store(original.clone(), false).unwrap();
        init_store(copy.clone(), false).unwrap();

        let copy_paths = StorePaths::new(copy);
        let mut config = read_config(&copy_paths).unwrap();
        config.sources.push(crate::source::SourceConfig {
            id: "team".to_owned(),
            kind: crate::source::SourceKind::Team,
            path: original.join("sources/team/checkout"),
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
        });
        write_config(&copy_paths, &config).unwrap();
        let foreign_err = read_config(&copy_paths).unwrap_err();
        assert!(
            foreign_err.to_string().contains("lies outside store"),
            "{foreign_err}"
        );

        // Case-insensitive collision within the same store must fail.
        config.sources.pop();
        for id in ["acme.Tools", "acme.tools"] {
            config.sources.push(crate::source::SourceConfig {
                id: id.to_owned(),
                kind: crate::source::SourceKind::Catalog,
                path: copy_paths.sources_dir.join(id).join("checkout"),
                subpath: None,
                priority: 10,
                namespace: None,
                enabled: true,
                trusted: false,
                url: None,
                branch: None,
                update_policy: None,
                selection: Vec::new(),
                declared_by: None,
                declared_ref: None,
            });
        }
        write_config(&copy_paths, &config).unwrap();
        let case_err = read_config(&copy_paths).unwrap_err();
        assert!(
            case_err.to_string().contains("case-insensitively"),
            "{case_err}"
        );
    }

    #[test]
    fn forward_incompatible_state_is_not_wiped_by_init_and_named_builtin_is_grandfathered() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store.clone());

        // A grandfathered 1.12 named target called `antigravity` backed by `generic` must still load.
        let target_dir = temp.path().join("skills");
        fs::create_dir_all(&target_dir).unwrap();
        let canonical = comparable_path(&target_dir);
        let mut grandfathered_state = read_state(&paths).unwrap();
        let mut extra = BTreeMap::new();
        extra.insert(
            "instance_provider".to_owned(),
            toml::Value::String("generic".to_owned()),
        );
        grandfathered_state.targets.push(TargetState {
            id: "antigravity".to_owned(),
            path: canonical.clone(),
            canonical_path: canonical,
            enabled: true,
            extra,
        });
        write_state_with_declared_targets(&paths, &grandfathered_state).unwrap();
        assert!(read_state(&paths).is_ok());

        // An unknown future provider must return StateError (not CorruptState), and init must NOT wipe state.toml.
        let mut future_state = grandfathered_state;
        future_state.targets[0].extra.insert(
            "instance_provider".to_owned(),
            toml::Value::String("future-agent-2030".to_owned()),
        );
        write_state_with_declared_targets(&paths, &future_state).unwrap();
        let state_before = fs::read_to_string(&paths.state_file).unwrap();
        let err = read_state(&paths).unwrap_err();
        assert!(matches!(err, DaloError::StateError { .. }), "{err:?}");
        assert!(err.to_string().contains("dalo target unlink"), "{err}");
        assert!(init_store(store, false).is_err());
        assert_eq!(
            fs::read_to_string(&paths.state_file).unwrap(),
            state_before,
            "init must not wipe forward-incompatible state.toml"
        );
    }

    #[test]
    fn write_toml_atomic_should_skip_unchanged_rewrites() {
        use std::os::unix::fs::MetadataExt;

        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        let state = read_state(&paths).unwrap();
        let before = fs::metadata(&paths.state_file).unwrap();
        write_state(&paths, &state).unwrap();
        let after = fs::metadata(&paths.state_file).unwrap();
        assert_eq!(
            before.ino(),
            after.ino(),
            "unchanged state.toml should not be rewritten via a new temp file"
        );
    }

    #[test]
    fn write_toml_atomic_should_write_through_a_symlinked_store_file() {
        use std::os::unix::fs::MetadataExt;

        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        let dotfiles = temp.path().join("dotfiles");
        fs::create_dir(&dotfiles).unwrap();
        let real = dotfiles.join("config.toml");
        fs::rename(&paths.config_file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &paths.config_file).unwrap();

        let mut config = read_config(&paths).unwrap();
        config.settings.autosync = !config.settings.autosync;
        write_config(&paths, &config).unwrap();

        assert_eq!(fs::read_link(&paths.config_file).unwrap(), real);
        assert_eq!(
            read_config(&paths).unwrap().settings.autosync,
            config.settings.autosync
        );
        assert_eq!(
            fs::read_dir(&dotfiles).unwrap().count(),
            1,
            "the temp file is renamed onto the real file"
        );

        // An unchanged rewrite leaves the target file as it is.
        let before = fs::metadata(&real).unwrap().ino();
        write_config(&paths, &config).unwrap();
        assert_eq!(fs::metadata(&real).unwrap().ino(), before);
    }

    #[test]
    fn write_toml_atomic_should_refuse_a_dangling_or_special_store_link() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        let lock = read_user_lock(&paths).unwrap();
        fs::remove_file(&paths.lock_file).unwrap();

        let missing = temp.path().join("dotfiles/lock.toml");
        std::os::unix::fs::symlink(&missing, &paths.lock_file).unwrap();
        let error = write_toml_atomic(&paths.lock_file, &lock).unwrap_err();
        assert!(
            matches!(error, DaloError::InvalidStorePath { .. }),
            "{error:?}"
        );
        assert!(!missing.exists(), "a dangling link is never followed");
        assert!(
            fs::symlink_metadata(&paths.lock_file)
                .unwrap()
                .file_type()
                .is_symlink(),
            "a dangling link is never replaced by a regular file"
        );

        let directory = temp.path().join("directory");
        fs::create_dir(&directory).unwrap();
        fs::remove_file(&paths.lock_file).unwrap();
        std::os::unix::fs::symlink(&directory, &paths.lock_file).unwrap();
        let error = write_toml_atomic(&paths.lock_file, &lock).unwrap_err();
        assert!(error.to_string().contains("not a regular file"), "{error}");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
    }

    #[test]
    fn write_toml_atomic_should_refuse_a_regular_store_file_swapped_for_a_symlink() {
        // A store file replaced by a link to an unrelated private file
        // between the read and the rename must not overwrite that file.
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        let private = temp.path().join("private.txt");
        fs::write(&private, "secret\n").unwrap();

        let error = write_store_file(&paths.lock_file, b"version = 3\n", || {
            fs::remove_file(&paths.lock_file).unwrap();
            std::os::unix::fs::symlink(&private, &paths.lock_file).unwrap();
        })
        .unwrap_err();

        assert!(
            matches!(error, DaloError::InvalidStorePath { .. }),
            "{error:?}"
        );
        assert_eq!(fs::read_to_string(&private).unwrap(), "secret\n");
        assert_eq!(fs::read_link(&paths.lock_file).unwrap(), private);
    }

    #[test]
    fn write_toml_atomic_should_refuse_a_store_link_changed_before_the_write() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        let dotfiles = temp.path().join("dotfiles");
        fs::create_dir(&dotfiles).unwrap();
        let real = dotfiles.join("lock.toml");
        fs::rename(&paths.lock_file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &paths.lock_file).unwrap();
        let original = fs::read(&real).unwrap();
        let private = temp.path().join("private.txt");
        fs::write(&private, "secret\n").unwrap();

        // The link is retargeted to an unrelated file.
        let error = write_store_file(&paths.lock_file, b"version = 3\n", || {
            fs::remove_file(&paths.lock_file).unwrap();
            std::os::unix::fs::symlink(&private, &paths.lock_file).unwrap();
        })
        .unwrap_err();
        assert!(error.to_string().contains("changed"), "{error}");
        assert_eq!(fs::read_to_string(&private).unwrap(), "secret\n");
        assert_eq!(fs::read(&real).unwrap(), original);
        assert_eq!(fs::read_link(&paths.lock_file).unwrap(), private);

        // The link stays, but the file it resolves to is swapped for a link
        // to the unrelated file.
        fs::remove_file(&paths.lock_file).unwrap();
        std::os::unix::fs::symlink(&real, &paths.lock_file).unwrap();
        let moved = dotfiles.join("lock.toml.orig");
        let error = write_store_file(&paths.lock_file, b"version = 3\n", || {
            fs::rename(&real, &moved).unwrap();
            std::os::unix::fs::symlink(&private, &real).unwrap();
        })
        .unwrap_err();
        assert!(error.to_string().contains("changed"), "{error}");
        assert_eq!(fs::read_to_string(&private).unwrap(), "secret\n");
        assert_eq!(fs::read(&moved).unwrap(), original);
        assert_eq!(fs::read_link(&real).unwrap(), private);
        assert_eq!(
            fs::read_dir(&dotfiles).unwrap().count(),
            2,
            "no temp file is left behind"
        );
    }

    #[test]
    fn write_toml_atomic_should_refuse_a_fifo_without_waiting_on_it() {
        use std::os::unix::fs::FileTypeExt;

        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        let config = read_config(&paths).unwrap();
        fs::remove_file(&paths.approvals_file).unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(&paths.approvals_file)
            .status();
        if !status.is_ok_and(|status| status.success()) {
            return;
        }

        // Without the type check this read would block forever.
        let error = write_toml_atomic(&paths.approvals_file, &config).unwrap_err();

        assert!(error.to_string().contains("not a regular file"), "{error}");
        assert!(
            fs::symlink_metadata(&paths.approvals_file)
                .unwrap()
                .file_type()
                .is_fifo()
        );

        // A link to a FIFO is refused the same way.
        let fifo = temp.path().join("approvals.fifo");
        fs::rename(&paths.approvals_file, &fifo).unwrap();
        std::os::unix::fs::symlink(&fifo, &paths.approvals_file).unwrap();
        let error = write_toml_atomic(&paths.approvals_file, &config).unwrap_err();
        assert!(error.to_string().contains("not a regular file"), "{error}");
        assert!(fs::symlink_metadata(&fifo).unwrap().file_type().is_fifo());
    }

    #[test]
    fn store_reads_should_include_path_on_io_errors() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        init_store(store.clone(), false).unwrap();
        let paths = StorePaths::new(store);
        fs::remove_file(&paths.approvals_file).unwrap();
        fs::create_dir(&paths.approvals_file).unwrap();
        let err = read_approvals(&paths).unwrap_err();
        assert!(matches!(err, DaloError::IoAt { op: "read", .. }), "{err:?}");
        assert!(
            err.to_string()
                .contains(&paths.approvals_file.display().to_string()),
            "{err}"
        );
    }
}
