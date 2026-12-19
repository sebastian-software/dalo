//! Agent target registry and detection.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{DaloError, DaloResult};
use crate::store::{self, StateFile, StorePaths, TargetState};

/// Target support level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetSupport {
    /// Supported V1 target: its skill directory and symlink discovery are
    /// verified against a named agent release in `docs/agents.md`.
    Supported,
    /// Known but unverified target. No built-in target uses this level in V1;
    /// it stays available for targets registered before verification.
    Experimental,
}

impl TargetSupport {
    /// Text label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Experimental => "experimental",
        }
    }
}

/// Static target registry entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetRegistryEntry {
    /// Target ID.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Default skill path.
    pub default_path: Option<&'static str>,
    /// Support level.
    pub support: TargetSupport,
}

/// One detected target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetDetection {
    /// Target ID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Support level.
    pub support: TargetSupport,
    /// Linked path when configured, otherwise the expanded default path when known.
    pub path: Option<PathBuf>,
    /// Whether the path currently exists.
    pub exists: bool,
    /// Whether the target is linked in state.
    pub linked: bool,
}

/// Target detection report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetDetectReport {
    /// Detected targets.
    pub targets: Vec<TargetDetection>,
}

/// One verified native instruction-file destination shared by logical targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionFileDestination {
    /// Logical target IDs that resolve to this physical file.
    pub logical_targets: Vec<String>,
    /// Effective physical instruction-file path.
    pub path: PathBuf,
}

/// One linked target skipped during global instruction resolution because it has
/// no verified single native global instruction file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkippedInstructionTarget {
    /// Logical target ID.
    pub target_id: String,
    /// Underlying provider ID.
    pub provider_id: String,
    /// Human-readable explanation.
    pub reason: String,
}

/// Resolution of global instruction-file destinations across all linked targets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LinkedInstructionResolution {
    /// De-duplicated physical destinations for linked targets with native support.
    pub destinations: Vec<InstructionFileDestination>,
    /// Linked targets skipped cleanly because they lack a verified global instruction file.
    pub skipped_targets: Vec<SkippedInstructionTarget>,
}

/// Target link status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetLinkStatus {
    /// Link would be created in dry-run mode.
    Planned,
    /// Target was linked.
    Linked,
    /// Existing target was updated.
    Updated,
    /// Target was already linked with the same path.
    Existing,
}

impl TargetLinkStatus {
    /// Text label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Linked => "linked",
            Self::Updated => "updated",
            Self::Existing => "existing",
        }
    }
}

/// Target link report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetLinkReport {
    /// Target ID.
    pub target_id: String,
    /// Expanded path.
    pub path: PathBuf,
    /// Canonical path.
    pub canonical_path: PathBuf,
    /// Link status.
    pub status: TargetLinkStatus,
    /// Whether the directory was created.
    pub created_dir: bool,
}

/// Target unlink status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetUnlinkStatus {
    /// Unlink would run in dry-run mode.
    Planned,
    /// Target was unlinked.
    Unlinked,
    /// Target was not linked.
    Missing,
}

impl TargetUnlinkStatus {
    /// Text label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Unlinked => "unlinked",
            Self::Missing => "missing",
        }
    }
}

/// Target unlink report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetUnlinkReport {
    /// Target ID.
    pub target_id: String,
    /// Unlink status.
    pub status: TargetUnlinkStatus,
    /// Managed global instruction blocks removed (or planned for removal) from
    /// this target's native global instruction file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instruction_removals: Vec<crate::instructions::InstructionTargetOperationReport>,
}

/// Built-in target IDs as the `target link` hints spell them.
///
/// [`registry`] is the source of truth; `link_hint_should_name_every_builtin`
/// keeps this list and the CLI long help in step with it, so a newly supported
/// target cannot be left out of the command Dalo tells people to run.
pub const LINK_HINT_TARGETS: &str =
    "codex|claude|cursor|openclaw|hermes|opencode|antigravity|generic";

/// Return the built-in target registry.
#[must_use]
pub fn registry() -> &'static [TargetRegistryEntry] {
    &[
        TargetRegistryEntry {
            id: "codex",
            name: "Codex",
            default_path: Some("~/.agents/skills"),
            support: TargetSupport::Supported,
        },
        TargetRegistryEntry {
            id: "claude",
            name: "Claude Code",
            default_path: Some("~/.claude/skills"),
            support: TargetSupport::Supported,
        },
        TargetRegistryEntry {
            id: "cursor",
            name: "Cursor",
            default_path: Some("~/.cursor/skills"),
            support: TargetSupport::Supported,
        },
        TargetRegistryEntry {
            id: "openclaw",
            name: "OpenClaw",
            default_path: Some("~/.agents/skills"),
            support: TargetSupport::Supported,
        },
        TargetRegistryEntry {
            id: "hermes",
            name: "Hermes",
            default_path: Some("~/.hermes/skills"),
            support: TargetSupport::Supported,
        },
        TargetRegistryEntry {
            id: "opencode",
            name: "OpenCode",
            default_path: Some("~/.config/opencode/skills"),
            support: TargetSupport::Supported,
        },
        TargetRegistryEntry {
            id: "antigravity",
            name: "Google Antigravity",
            default_path: Some("~/.gemini/config/skills"),
            support: TargetSupport::Supported,
        },
        TargetRegistryEntry {
            id: "generic",
            name: "Generic folder",
            default_path: None,
            support: TargetSupport::Supported,
        },
    ]
}

/// Resolve the verified native user-level instruction file for one built-in provider,
/// returning `Ok(None)` for targets without a verified single global Markdown file.
pub fn native_instruction_file_for_provider(provider_id: &str) -> DaloResult<Option<PathBuf>> {
    Ok(
        native_instruction_path_for_provider(provider_id)?
            .map(|path| store::comparable_path(&path)),
    )
}

/// The absolute path of a built-in provider's native instruction file as it
/// is spelled, before any link in it is resolved.
fn native_instruction_path_for_provider(provider_id: &str) -> DaloResult<Option<PathBuf>> {
    let default_config_dir = |name: &str| {
        env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join(name))
            .ok_or_else(|| DaloError::StateError {
                reason: "HOME is required to resolve native instruction files".to_owned(),
            })
    };

    let path = match provider_id {
        "codex" => Some(
            match env::var_os("CODEX_HOME") {
                Some(path) => PathBuf::from(path),
                None => default_config_dir(".codex")?,
            }
            .join("AGENTS.md"),
        ),
        "claude" => Some(
            match env::var_os("CLAUDE_CONFIG_DIR") {
                Some(path) => PathBuf::from(path),
                None => default_config_dir(".claude")?,
            }
            .join("CLAUDE.md"),
        ),
        "antigravity" => Some(default_config_dir(".gemini")?.join("AGENTS.md")),
        "opencode" => Some(
            if let Some(path) = env::var_os("OPENCODE_CONFIG_DIR").filter(|p| !p.is_empty()) {
                PathBuf::from(path)
            } else if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|p| !p.is_empty()) {
                PathBuf::from(xdg).join("opencode")
            } else {
                default_config_dir(".config")?.join("opencode")
            }
            .join("AGENTS.md"),
        ),
        _ => None,
    };

    path.map(|candidate| spelled_absolute_path(&candidate))
        .transpose()
}

/// `path` made absolute without resolving any link in it.
fn spelled_absolute_path(path: &Path) -> DaloResult<PathBuf> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    Ok(env::current_dir()?.join(path))
}

/// Resolve the native global instruction file for one linked target state,
/// honoring named instance roots where applicable.
pub fn native_instruction_file_for_target(target: &TargetState) -> DaloResult<Option<PathBuf>> {
    Ok(native_instruction_path_for_target(target)?.map(|path| store::comparable_path(&path)))
}

/// The absolute path of a target's native instruction file as it is
/// spelled, before any link in it is resolved.
fn native_instruction_path_for_target(target: &TargetState) -> DaloResult<Option<PathBuf>> {
    let provider = target.provider_id();
    if target.id == provider {
        return native_instruction_path_for_provider(provider);
    }
    let file_name = match provider {
        "claude" => "CLAUDE.md",
        "codex" | "antigravity" | "opencode" => "AGENTS.md",
        _ => return Ok(None),
    };
    let Some(root) = target.configured_hook_root() else {
        return native_instruction_path_for_provider(provider);
    };
    spelled_absolute_path(&root.join(file_name)).map(Some)
}

/// `path` with its folder resolved but not the file itself, so a file that
/// is a link to another file keeps its own name.
fn path_with_resolved_folder(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => store::comparable_path(parent).join(name),
        _ => store::comparable_path(path),
    }
}

/// Return whether `path` names, by its own spelling, the native instruction
/// file of a built-in provider or of one of `targets`.
///
/// Unlike [`is_known_native_instruction_file`], a file is not counted just
/// because it resolves to the same file: a project file that a target's
/// instruction file links to stays a project file. Links in the folders of
/// either path are still resolved.
#[must_use]
pub fn names_native_instruction_file(path: &Path, targets: &[TargetState]) -> bool {
    let Ok(absolute) = spelled_absolute_path(path) else {
        return false;
    };
    let spelled = path_with_resolved_folder(&absolute);
    ["codex", "claude", "antigravity", "opencode"]
        .into_iter()
        .filter_map(|provider| {
            native_instruction_path_for_provider(provider)
                .ok()
                .flatten()
        })
        .chain(
            targets
                .iter()
                .filter_map(|target| native_instruction_path_for_target(target).ok().flatten()),
        )
        .any(|native| same_directory_entry(&path_with_resolved_folder(&native), &spelled))
}

/// The configured target whose native instruction file `path` names, by the
/// same rules as [`names_native_instruction_file`].
pub fn native_instruction_file_owner(path: &Path, targets: &[TargetState]) -> Option<String> {
    let absolute = spelled_absolute_path(path).ok()?;
    let spelled = path_with_resolved_folder(&absolute);
    targets
        .iter()
        .find(|target| {
            native_instruction_path_for_target(target)
                .ok()
                .flatten()
                .is_some_and(|native| {
                    same_directory_entry(&path_with_resolved_folder(&native), &spelled)
                })
        })
        .map(|target| target.id.clone())
}

/// Whether two paths with resolved folders name one directory entry.
///
/// Equal spellings always do. On a case-insensitive file system, such as
/// the macOS default, `CLAUDE.md` and `claude.md` in one folder name the
/// same entry too, so a spelling that differs only in letter case counts
/// when both entries exist and are the same entry: same device and inode,
/// read without following a final link. When neither exists, for example
/// after the file was deleted, it counts when the folder is on a
/// case-insensitive file system. A case-sensitive file system keeps two
/// such names apart, as two entries with their own inodes, and a hard link
/// under another name never counts.
fn same_directory_entry(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    if left == right {
        return true;
    }
    let (Some(left_folder), Some(left_name), Some(right_folder), Some(right_name)) = (
        left.parent(),
        left.file_name(),
        right.parent(),
        right.file_name(),
    ) else {
        return false;
    };
    if left_folder != right_folder
        || left_name.to_string_lossy().to_lowercase() != right_name.to_string_lossy().to_lowercase()
    {
        return false;
    }
    match (fs::symlink_metadata(left), fs::symlink_metadata(right)) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        (Err(left), Err(right))
            if left.kind() == std::io::ErrorKind::NotFound
                && right.kind() == std::io::ErrorKind::NotFound =>
        {
            folder_is_case_insensitive(left_folder)
        }
        _ => false,
    }
}

/// Whether names in `folder` are looked up without regard to letter case.
///
/// Probed, not assumed: an entry whose name has an ASCII letter is looked
/// up again in another letter case, and the folder is case-insensitive when
/// that finds the same entry. The entry is one listed in the folder, or the
/// folder's own name in its parent, which needs no permission to list it;
/// failing both, the same is tried for each ancestor on the same device.
/// Anything that cannot be probed counts as case-sensitive, which keeps two
/// names apart.
fn folder_is_case_insensitive(folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    // Only ASCII letters are swapped: every case-insensitive file system
    // folds them, while folding rules for other letters differ.
    let swapped_case = |name: &std::ffi::OsStr| {
        let name = name.to_str()?;
        let swapped = name
            .chars()
            .map(|character| {
                if character.is_ascii_lowercase() {
                    character.to_ascii_uppercase()
                } else {
                    character.to_ascii_lowercase()
                }
            })
            .collect::<String>();
        (swapped != name).then_some(swapped)
    };
    let same_entry = |entry: &Path, alias: &Path| match (
        fs::symlink_metadata(entry),
        fs::symlink_metadata(alias),
    ) {
        (Ok(entry), Ok(alias)) => entry.dev() == alias.dev() && entry.ino() == alias.ino(),
        _ => false,
    };
    // Case sensitivity belongs to the file system, so any folder of the
    // same device can answer: the folder itself first, then its ancestors,
    // until one holds an entry whose name has an ASCII letter.
    let Ok(device) = fs::metadata(folder).map(|metadata| metadata.dev()) else {
        return false;
    };
    let on_device = |path: &Path| fs::metadata(path).is_ok_and(|metadata| metadata.dev() == device);
    for ancestor in folder.ancestors() {
        if !on_device(ancestor) {
            return false;
        }
        // An entry listed in this folder, when it may be listed.
        if let Ok(entries) = fs::read_dir(ancestor) {
            for entry in entries.flatten().take(64) {
                let name = entry.file_name();
                if let Some(swapped) = swapped_case(&name) {
                    return same_entry(&entry.path(), &ancestor.join(swapped));
                }
            }
        }
        // Its own name looked up in its parent, which needs no listing.
        if let (Some(parent), Some(name)) = (ancestor.parent(), ancestor.file_name())
            && on_device(parent)
            && let Some(swapped) = swapped_case(name)
        {
            return same_entry(ancestor, &parent.join(swapped));
        }
    }
    false
}

/// Whether `left` and `right` are both missing and name one directory
/// entry: the same path, or a spelling that differs only in letter case in
/// a folder on a case-insensitive file system. Such a deleted alias of a
/// file is otherwise indistinguishable from an unrelated name.
pub(crate) fn names_one_missing_entry(left: &Path, right: &Path) -> bool {
    let missing = |path: &Path| {
        fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    let (Ok(left), Ok(right)) = (spelled_absolute_path(left), spelled_absolute_path(right)) else {
        return false;
    };
    missing(&left)
        && missing(&right)
        && same_directory_entry(
            &path_with_resolved_folder(&left),
            &path_with_resolved_folder(&right),
        )
}

/// Return whether `path` matches any built-in provider's verified native global
/// instruction file (used to distinguish global target bindings from project files).
#[must_use]
pub fn is_known_native_instruction_file(path: &Path) -> bool {
    let comparable = store::absolute_path(path)
        .map(|abs| store::comparable_path(&abs))
        .unwrap_or_else(|_| store::comparable_path(path));
    for provider in ["codex", "claude", "antigravity", "opencode"] {
        if let Ok(Some(native)) = native_instruction_file_for_provider(provider)
            && native == comparable
        {
            return true;
        }
    }
    false
}

/// Resolve logical agent targets to verified native user-level instruction files.
///
/// Physical destinations are de-duplicated after resolving existing symlinks.
/// Targets without a verified native mapping fail closed instead of guessing.
pub fn resolve_instruction_files(
    target_ids: &[String],
) -> DaloResult<Vec<InstructionFileDestination>> {
    let mut destinations = BTreeMap::<PathBuf, Vec<String>>::new();

    for target_id in target_ids {
        registry_entry(target_id)?;
        let Some(path) = native_instruction_file_for_provider(target_id)? else {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "target `{target_id}` has no verified native instruction-file mapping; use an explicit file instead"
                ),
            });
        };
        destinations
            .entry(path)
            .or_default()
            .push(target_id.clone());
    }

    Ok(destinations
        .into_iter()
        .map(|(path, mut logical_targets)| {
            logical_targets.sort();
            logical_targets.dedup();
            InstructionFileDestination {
                logical_targets,
                path,
            }
        })
        .collect())
}

/// Resolve verified native global instruction destinations across all enabled linked targets.
///
/// Targets without a verified single global Markdown instruction file are reported
/// in `skipped_targets` rather than failing the operation.
pub fn resolve_linked_instruction_files(
    targets: &[TargetState],
) -> DaloResult<LinkedInstructionResolution> {
    let mut destinations = BTreeMap::<PathBuf, Vec<String>>::new();
    let mut skipped_targets = Vec::new();

    for target in targets.iter().filter(|target| target.enabled) {
        let provider_id = target.provider_id();
        match native_instruction_file_for_target(target)? {
            Some(path) => {
                destinations
                    .entry(path)
                    .or_default()
                    .push(target.id.clone());
            }
            None => {
                skipped_targets.push(SkippedInstructionTarget {
                    target_id: target.id.clone(),
                    provider_id: provider_id.to_owned(),
                    reason: format!(
                        "target `{}` has no verified native global instruction file",
                        target.id
                    ),
                });
            }
        }
    }

    skipped_targets.sort_by(|left, right| left.target_id.cmp(&right.target_id));
    let destinations = destinations
        .into_iter()
        .map(|(path, mut logical_targets)| {
            logical_targets.sort();
            logical_targets.dedup();
            InstructionFileDestination {
                logical_targets,
                path,
            }
        })
        .collect();

    Ok(LinkedInstructionResolution {
        destinations,
        skipped_targets,
    })
}

/// Detect target paths and current link state.
#[must_use = "the target detection report should be rendered or inspected"]
pub fn detect_targets(store_root: &Path) -> DaloResult<TargetDetectReport> {
    let paths = StorePaths::new(store_root.to_path_buf());
    let state = read_state_if_initialized(&paths)?;

    let mut targets = registry()
        .iter()
        .map(|entry| detect_entry(entry, state.as_ref()))
        .collect::<DaloResult<Vec<_>>>()?;

    if let Some(state) = &state {
        for target in state
            .targets
            .iter()
            .filter(|target| target.enabled && target.provider_id() != target.id)
        {
            let entry = registry_entry(target.provider_id())?;
            targets.push(TargetDetection {
                id: target.id.clone(),
                name: entry.name.to_owned(),
                support: entry.support,
                path: Some(target.path.clone()),
                exists: target.path.exists(),
                linked: true,
            });
        }
    }

    Ok(TargetDetectReport { targets })
}

/// Link a target.
pub fn link_target(
    store_root: &Path,
    target_id: &str,
    path_override: Option<&Path>,
    dry_run: bool,
) -> DaloResult<TargetLinkReport> {
    link_named_target(store_root, target_id, path_override, None, dry_run)
}

/// Link a provider under an optional distinct logical name.
pub fn link_named_target(
    store_root: &Path,
    target_id: &str,
    path_override: Option<&Path>,
    name: Option<&str>,
    dry_run: bool,
) -> DaloResult<TargetLinkReport> {
    let entry = registry_entry(target_id)?;
    let id = name.unwrap_or(entry.id);
    if let Some(name) = name {
        if !valid_instance_name(name) {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid or reserved target name `{name}`"),
            });
        }
        if path_override.is_none() {
            return Err(DaloError::InvalidArgument {
                reason: "named targets require an explicit path".to_owned(),
            });
        }
        if matches!(entry.id, "claude" | "codex")
            && path_override.and_then(Path::file_name) != Some(std::ffi::OsStr::new("skills"))
        {
            return Err(DaloError::InvalidArgument {
                reason: "named Claude and Codex target paths must end in `skills`".to_owned(),
            });
        }
    }
    let path = target_path(entry, path_override)?;
    let path = if name.is_some() {
        store::absolute_path(&path)?
    } else {
        path
    };
    let existed_before = fs::symlink_metadata(&path).is_ok();

    let paths = StorePaths::new(store_root.to_path_buf());
    let mut state = if dry_run && name.is_none() && !paths.state_file.exists() {
        StateFile::default()
    } else {
        store::read_state(&paths)?
    };

    let canonical_path = canonicalize_target_path(&path);
    if let Some(existing) = state.targets.iter().find(|target| target.id == id)
        && existing.provider_id() != entry.id
    {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "target name `{id}` already belongs to provider `{}`",
                existing.provider_id()
            ),
        });
    }
    let updated = upsert_target_state(&mut state, id, &path, &canonical_path)?;
    if name.is_some() {
        let target = state
            .targets
            .iter_mut()
            .find(|target| target.id == id)
            .expect("target just inserted");
        target.extra.insert(
            "instance_provider".to_owned(),
            toml::Value::String(entry.id.to_owned()),
        );
    }
    if matches!(entry.id, "claude" | "codex")
        && !crate::project::is_project_store(&paths.root)
        && state.targets.iter().any(|target| {
            target.enabled && target.provider_id() == entry.id && target.id != entry.id
        })
        && let Some(default) = state
            .targets
            .iter_mut()
            .find(|target| target.enabled && target.id == entry.id)
        && default.pinned_hook_root().is_none()
    {
        let root = default_hook_root(entry.id).ok_or_else(|| DaloError::StateError {
            reason: format!(
                "HOME is required to pin the {} hook configuration root",
                entry.id
            ),
        })?;
        let root = store::absolute_path(&root)?;
        let root = root.to_str().ok_or_else(|| DaloError::StateError {
            reason: "native hook configuration root is not valid UTF-8".to_owned(),
        })?;
        default.extra.insert(
            "instance_config_root".to_owned(),
            toml::Value::String(root.to_owned()),
        );
    }
    validate_target_state(&state, !crate::project::is_project_store(&paths.root))
        .map_err(|reason| DaloError::InvalidArgument { reason })?;
    let status = if dry_run {
        TargetLinkStatus::Planned
    } else {
        // Every store file this link writes must be writable before the
        // target directory is created or state.toml changes, so a blocked
        // link changes nothing.
        let mut store_files = vec![paths.state_file.as_path()];
        if paths.config_file.exists()
            && !crate::project::is_project_store(&paths.root)
            && store::read_config(&paths)?.targets != store::configured_targets_from_state(&state)
        {
            store_files.push(paths.config_file.as_path());
        }
        store::check_store_files_writable(&store_files)?;
        let created_dirs = if existed_before {
            if !fs::metadata(&path).is_ok_and(|metadata| metadata.is_dir()) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotADirectory,
                    format!("target path `{}` is not a directory", path.display()),
                )
                .into());
            }
            Vec::new()
        } else {
            create_target_directories(&path)?
        };
        if let Err(error) = commit_target_state(&paths, &state) {
            remove_created_target_directories(&created_dirs);
            return Err(error);
        }
        updated
    };

    Ok(TargetLinkReport {
        target_id: id.to_owned(),
        path,
        canonical_path,
        status,
        created_dir: !existed_before && !dry_run,
    })
}

pub(crate) fn valid_persisted_instance_name(name: &str) -> bool {
    name.len() <= 128
        && name
            .as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

pub(crate) fn valid_instance_name(name: &str) -> bool {
    valid_persisted_instance_name(name) && !registry().iter().any(|entry| entry.id == name)
}

pub(crate) fn validate_target_state(
    state: &StateFile,
    native_projections: bool,
) -> Result<(), String> {
    for (index, target) in state.targets.iter().enumerate() {
        if target.extra.contains_key("instance_config_root")
            && (!matches!(target.id.as_str(), "claude" | "codex")
                || target.extra.contains_key("instance_provider")
                || !target
                    .pinned_hook_root()
                    .is_some_and(|root| root.is_absolute() && !root.as_os_str().is_empty()))
        {
            return Err(format!(
                "invalid pinned hook root for target `{}`",
                target.id
            ));
        }
        let Some(value) = target.extra.get("instance_provider") else {
            continue;
        };
        let provider = value
            .as_str()
            .filter(|provider| registry().iter().any(|entry| entry.id == *provider))
            .ok_or_else(|| format!("invalid provider for target `{}`", target.id))?;
        // Grandfather existing named targets whose ID later became a built-in
        // target ID (for example `--name antigravity` created before 1.13), while
        // still rejecting malformed characters or reserved keywords.
        if !valid_persisted_instance_name(&target.id) {
            return Err(format!("invalid named target ID `{}`", target.id));
        }
        if !target.path.is_absolute()
            || !target.canonical_path.is_absolute()
            || store::comparable_path(&target.path)
                != store::comparable_path(&target.canonical_path)
            || (matches!(provider, "codex" | "claude")
                && target.path.file_name() != Some(std::ffi::OsStr::new("skills")))
        {
            return Err(format!(
                "invalid or changed path for named target `{}`",
                target.id
            ));
        }
        for (other_index, other) in state.targets.iter().enumerate() {
            if index == other_index {
                continue;
            }
            if target.id == other.id {
                return Err(format!("duplicate target ID `{}`", target.id));
            }
            if !target.enabled || !other.enabled || provider != other.provider_id() {
                continue;
            }
            let target_path = store::comparable_path(&target.path);
            let other_path = store::comparable_path(&other.path);
            let same_skills = target_path == other_path;
            let same_codex_plugins =
                native_projections
                    && provider == "codex"
                    && target.path.parent().zip(other.path.parent()).is_some_and(
                        |(left, right)| {
                            store::comparable_path(left) == store::comparable_path(right)
                        },
                    );
            let same_hooks = native_projections
                && matches!(provider, "codex" | "claude")
                && target.path.parent().is_some_and(|root| {
                    let other_root = other
                        .configured_hook_root()
                        .map(Path::to_path_buf)
                        .or_else(|| default_hook_root(provider));
                    other_root.is_some_and(|other_root| {
                        store::comparable_path(root) == store::comparable_path(&other_root)
                    })
                });
            if same_skills || same_codex_plugins || same_hooks {
                return Err(format!(
                    "targets `{}` and `{}` share a {provider} destination",
                    target.id, other.id
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn default_hook_root(provider: &str) -> Option<PathBuf> {
    match provider {
        "codex" => env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".codex"))
        }),
        "claude" => env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|home| home.join(".claude"))
            }),
        "antigravity" => env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join(".gemini").join("config")),
        _ => None,
    }
}

fn missing_target_directories(path: &Path) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    let mut current = Some(path);
    while let Some(candidate) = current.filter(|path| !path.as_os_str().is_empty()) {
        if fs::symlink_metadata(candidate).is_ok() {
            break;
        }
        missing.push(candidate.to_path_buf());
        current = candidate.parent();
    }
    missing.reverse();
    missing
}

fn create_target_directories(path: &Path) -> DaloResult<Vec<PathBuf>> {
    let mut created = Vec::new();
    for candidate in missing_target_directories(path) {
        match fs::create_dir(&candidate) {
            Ok(()) => created.push(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                remove_created_target_directories(&created);
                return Err(DaloError::IoAt {
                    op: "create directory",
                    path: candidate,
                    source: error,
                });
            }
        }
    }

    if !fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        remove_created_target_directories(&created);
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            format!("target path `{}` is not a directory", path.display()),
        )
        .into());
    }

    Ok(created)
}

fn remove_created_target_directories(created: &[PathBuf]) {
    for path in created.iter().rev() {
        // Removing only directories that this operation observed as missing
        // avoids touching pre-existing parents. Stop at the first non-empty
        // or otherwise unavailable directory so concurrent content is kept.
        if fs::remove_dir(path).is_err() {
            break;
        }
    }
}

/// Unlink a target from state and remove Dalo-owned global instruction blocks
/// from its native global instruction file when no other linked target shares it.
pub fn unlink_target(
    store_root: &Path,
    target_id: &str,
    dry_run: bool,
) -> DaloResult<TargetUnlinkReport> {
    let paths = StorePaths::new(store_root.to_path_buf());
    let state = store::read_state_for_target_recovery(&paths)?;
    if !state.targets.iter().any(|target| target.id == target_id) {
        registry_entry(target_id)?;
    }
    let original_len = state.targets.len();
    let removed_target = state
        .targets
        .iter()
        .find(|target| target.id == target_id)
        .cloned();
    let linked = removed_target.is_some();
    let configured_targets = state.targets.clone();

    let mut planned_removal = None;
    if let Some(target_to_remove) = &removed_target
        && !crate::project::is_project_store(&paths.root)
        && paths.config_file.exists()
        && let Ok(Some(native_file)) = native_instruction_file_for_target(target_to_remove)
    {
        let still_shared = state
            .targets
            .iter()
            .filter(|other| other.id != target_id && other.enabled)
            .any(|other| {
                native_instruction_file_for_target(other)
                    .ok()
                    .flatten()
                    .is_some_and(|other_file| other_file == native_file)
            });
        if !still_shared {
            let config = store::read_config(&paths)?;
            if !config.instructions.global.is_empty() {
                planned_removal = Some((config.instructions.global, native_file));
            }
        }
    }

    // Everything that can fail without touching a file is settled first:
    // the remaining targets must validate, and every store file this unlink
    // writes must be writable. A blocked unlink then changes nothing.
    let remaining_state = if dry_run {
        None
    } else {
        let mut remaining = state;
        remaining.targets.retain(|target| target.id != target_id);
        validate_target_state(&remaining, !crate::project::is_project_store(&paths.root))
            .map_err(|reason| DaloError::StateError { reason })?;
        remaining.rebuild_materialization_dirs_for_removal()?;
        let mut store_files = vec![paths.state_file.as_path()];
        if paths.config_file.exists() && !crate::project::is_project_store(&paths.root) {
            store_files.push(paths.config_file.as_path());
        }
        if planned_removal.is_some() {
            store_files.push(paths.lock_file.as_path());
        }
        store::check_store_files_writable(&store_files)?;
        Some(remaining)
    };

    let mut instruction_removals = Vec::new();
    let mut instruction_rollback = None;
    if let Some((global_packs, native_file)) = &planned_removal {
        let removal = crate::instructions::remove_global_packs_from_target(
            &paths,
            global_packs,
            target_id,
            native_file,
            &configured_targets,
            dry_run,
        )?;
        instruction_removals = removal.operations;
        instruction_rollback = removal.rollback;
    }

    let status = match remaining_state {
        None if linked => TargetUnlinkStatus::Planned,
        None => TargetUnlinkStatus::Missing,
        Some(remaining) => {
            if let Err(error) = commit_target_state(&paths, &remaining) {
                return Err(undo_instruction_removal(error, instruction_rollback));
            }
            if remaining.targets.len() == original_len {
                TargetUnlinkStatus::Missing
            } else {
                TargetUnlinkStatus::Unlinked
            }
        }
    };

    Ok(TargetUnlinkReport {
        target_id: target_id.to_owned(),
        status,
        instruction_removals,
    })
}

/// Writes the linked or unlinked `state.toml`, then mirrors it into
/// `config.toml`; if the config write fails, `state.toml` is put back.
fn commit_target_state(paths: &StorePaths, state: &StateFile) -> DaloResult<()> {
    let state_undo = store::write_state_with_undo(paths, state)?;
    match store::sync_config_targets_from_state(paths, state) {
        Ok(()) => Ok(()),
        Err(error) => match state_undo.restore() {
            Ok(()) => Err(error),
            Err(restore_error) => Err(DaloError::StateError {
                reason: format!("{error}; state.toml could not be restored: {restore_error}"),
            }),
        },
    }
}

/// Restores the instruction file and `lock.toml` an unlink changed before
/// its `state.toml` or `config.toml` write failed.
fn undo_instruction_removal(
    error: DaloError,
    rollback: Option<crate::instructions::GlobalPackRemovalRollback>,
) -> DaloError {
    match rollback.map(crate::instructions::GlobalPackRemovalRollback::restore) {
        Some(Err(restore_error)) => DaloError::StateError {
            reason: format!(
                "{error}; the removed instruction blocks could not be restored: {restore_error}"
            ),
        },
        _ => error,
    }
}

fn detect_entry(
    entry: &TargetRegistryEntry,
    state: Option<&StateFile>,
) -> DaloResult<TargetDetection> {
    let linked_target = state.and_then(|state| {
        state
            .targets
            .iter()
            .find(|target| target.id == entry.id && target.enabled)
    });
    let path = if let Some(target) = linked_target {
        Some(target.path.clone())
    } else {
        entry
            .default_path
            .map(PathBuf::from)
            .map(|path| store::expand_user_path(&path))
            .transpose()?
    };
    let exists = path.as_ref().is_some_and(|path| path.exists());
    let linked = linked_target.is_some();

    Ok(TargetDetection {
        id: entry.id.to_owned(),
        name: entry.name.to_owned(),
        support: entry.support,
        path,
        exists,
        linked,
    })
}

fn read_state_if_initialized(paths: &StorePaths) -> DaloResult<Option<StateFile>> {
    if paths.state_file.exists() {
        Ok(Some(store::read_state(paths)?))
    } else {
        Ok(None)
    }
}

fn registry_entry(target_id: &str) -> DaloResult<&'static TargetRegistryEntry> {
    registry()
        .iter()
        .find(|entry| entry.id == target_id)
        .ok_or_else(|| {
            DaloError::unknown_target(
                target_id,
                registry().iter().map(|entry| entry.id.to_owned()).collect(),
            )
        })
}

fn target_path(entry: &TargetRegistryEntry, path_override: Option<&Path>) -> DaloResult<PathBuf> {
    if let Some(path) = path_override {
        return store::expand_user_path(path);
    }

    let Some(default_path) = entry.default_path else {
        return Err(DaloError::TargetPathRequired {
            target: entry.id.to_owned(),
        });
    };

    store::expand_user_path(Path::new(default_path))
}

fn canonicalize_target_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }

    // The directory may not exist yet (notably during dry-run, which skips
    // `create_dir_all`). Canonicalize the parent and re-attach the final
    // component so a symlinked ancestor (e.g. `/var` -> `/private/var`) resolves
    // identically whether or not the leaf exists. This keeps the dry-run
    // "planned" canonical path equal to what the real run later persists.
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(file_name)) => match parent.canonicalize() {
            Ok(canonical_parent) => canonical_parent.join(file_name),
            Err(_) => path.to_path_buf(),
        },
        _ => path.to_path_buf(),
    }
}

fn upsert_target_state(
    state: &mut StateFile,
    target_id: &str,
    path: &Path,
    canonical_path: &Path,
) -> DaloResult<TargetLinkStatus> {
    let existing = state
        .targets
        .iter_mut()
        .find(|target| target.id == target_id);

    let status = if let Some(target) = existing {
        if target.path == path && target.canonical_path == canonical_path && target.enabled {
            TargetLinkStatus::Existing
        } else {
            target.path = path.to_path_buf();
            target.canonical_path = canonical_path.to_path_buf();
            target.enabled = true;
            TargetLinkStatus::Updated
        }
    } else {
        state.targets.push(TargetState {
            id: target_id.to_owned(),
            path: path.to_path_buf(),
            canonical_path: canonical_path.to_path_buf(),
            enabled: true,
            extra: Default::default(),
        });
        TargetLinkStatus::Linked
    };

    state.rebuild_materialization_dirs()?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_only_aliases_of_missing_files_follow_the_folder_case_sensitivity() {
        // Whatever the file system, the answer for a missing file agrees
        // with what a lookup in another letter case finds for an existing
        // one.
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let folder = fs::canonicalize(temp.path()).expect("tempdir should resolve");
        fs::write(folder.join("Probe"), "").expect("probe should be written");
        let insensitive = fs::symlink_metadata(folder.join("pROBE")).is_ok();
        assert_eq!(folder_is_case_insensitive(&folder), insensitive);
        assert_eq!(
            same_directory_entry(&folder.join("CLAUDE.md"), &folder.join("claude.md")),
            insensitive
        );
        assert!(!same_directory_entry(
            &folder.join("CLAUDE.md"),
            &folder.join("other.md")
        ));
        // An entry without an ASCII letter, which file systems fold by
        // differing rules, never decides the answer.
        let unicode = tempfile::tempdir().expect("tempdir should be created");
        let unicode = fs::canonicalize(unicode.path()).expect("tempdir should resolve");
        fs::write(unicode.join("0\u{131}"), "").expect("entry should be written");
        fs::write(unicode.join("Probe"), "").expect("probe should be written");
        assert_eq!(folder_is_case_insensitive(&unicode), insensitive);
        // An empty folder without an ASCII letter in its name is answered
        // by an ancestor on the same device.
        let digits = folder.join("123");
        fs::create_dir(&digits).expect("folder should be created");
        assert_eq!(folder_is_case_insensitive(&digits), insensitive);
        // A parent that may be entered but not listed still answers
        // through the folder's own name.
        let locked = folder.join("Locked");
        let inner = locked.join("Inner");
        fs::create_dir_all(&inner).expect("folders should be created");
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o111))
                .expect("permissions should be set");
            let answer = folder_is_case_insensitive(&inner);
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
                .expect("permissions should be restored");
            assert_eq!(answer, insensitive);
        }
        // An existing file and a missing name are two entries.
        fs::write(folder.join("AGENTS.md"), "").expect("file should be written");
        if !insensitive {
            assert!(!same_directory_entry(
                &folder.join("AGENTS.md"),
                &folder.join("agents.md")
            ));
        }
    }

    #[test]
    fn named_targets_preserve_provider_and_reject_conflicts() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        let first = temp.path().join("one/skills");
        let second = temp.path().join("two/skills");
        store::init_store(root.clone(), false).unwrap();
        link_target(&root, "claude", Some(&first), false).unwrap();
        link_named_target(&root, "claude", Some(&second), Some("claude-eg"), false).unwrap();
        let state = store::read_state(&StorePaths::new(root.clone())).unwrap();
        assert_eq!(state.schema_version, 2);
        assert_eq!(state.targets[1].provider_id(), "claude");
        let pinned = state.targets[0].pinned_hook_root().unwrap().to_path_buf();
        assert!(
            detect_targets(&root)
                .unwrap()
                .targets
                .iter()
                .any(|t| t.id == "claude-eg" && t.linked)
        );
        assert!(
            link_named_target(&root, "codex", Some(&second), Some("claude-eg"), false).is_err()
        );
        assert!(link_named_target(&root, "claude", Some(&first), Some("another"), false).is_err());
        assert!(link_named_target(&root, "claude", Some(&second), Some("codex"), false).is_err());
        assert!(link_named_target(&root, "claude", Some(&second), Some("../bad"), false).is_err());
        assert!(link_named_target(&root, "claude", Some(temp.path()), Some("bad"), false).is_err());
        unlink_target(&root, "claude-eg", false).unwrap();
        let state = store::read_state(&StorePaths::new(root)).unwrap();
        assert_eq!(state.targets.len(), 1);
        assert_eq!(state.targets[0].id, "claude");
        assert_eq!(state.targets[0].pinned_hook_root(), Some(pinned.as_path()));
    }

    #[test]
    fn legacy_state_is_upgraded_when_named_target_is_written() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        store::init_store(root.clone(), false).unwrap();
        let paths = StorePaths::new(root.clone());
        let original = fs::read_to_string(&paths.state_file).unwrap();
        fs::write(
            &paths.state_file,
            original.replace("schema_version = 2", "schema_version = 1"),
        )
        .unwrap();
        link_named_target(
            &root,
            "claude",
            Some(&temp.path().join("alt/skills")),
            Some("alt"),
            false,
        )
        .unwrap();
        assert!(
            fs::read_to_string(paths.state_file)
                .unwrap()
                .contains("schema_version = 2")
        );
    }

    #[test]
    fn legacy_dry_run_does_not_require_initialized_store() {
        let temp = tempfile::tempdir().unwrap();
        let result = link_target(
            &temp.path().join("missing"),
            "generic",
            Some(&temp.path().join("skills")),
            true,
        )
        .unwrap();
        assert_eq!(result.status, TargetLinkStatus::Planned);
        assert!(!result.path.exists());
    }

    #[test]
    fn legacy_unknown_provider_field_stays_inert_after_migration() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        store::init_store(root.clone(), false).unwrap();
        link_target(&root, "generic", Some(&temp.path().join("first")), false).unwrap();
        let paths = StorePaths::new(root.clone());
        let original = fs::read_to_string(&paths.state_file).unwrap();
        let legacy = original
            .replace("schema_version = 2", "schema_version = 1")
            .replace(
                "id = \"generic\"",
                "id = \"generic\"\nprovider = \"future-value\"",
            );
        fs::write(&paths.state_file, legacy).unwrap();
        link_named_target(
            &root,
            "claude",
            Some(&temp.path().join("alt/skills")),
            Some("alt"),
            false,
        )
        .unwrap();
        let state = store::read_state(&paths).unwrap();
        assert_eq!(state.targets[0].provider_id(), "generic");
        assert_eq!(
            state.targets[0].extra["provider"].as_str(),
            Some("future-value")
        );
    }

    #[test]
    fn named_codex_rejects_shared_legacy_plugin_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        store::init_store(root.clone(), false).unwrap();
        link_target(
            &root,
            "codex",
            Some(&temp.path().join("config/custom")),
            false,
        )
        .unwrap();
        assert!(
            link_named_target(
                &root,
                "codex",
                Some(&temp.path().join("config/skills")),
                Some("other"),
                true
            )
            .is_err()
        );
    }

    #[test]
    fn registry_should_include_v1_targets() {
        let ids = registry().iter().map(|entry| entry.id).collect::<Vec<_>>();

        assert_eq!(
            ids,
            [
                "codex",
                "claude",
                "cursor",
                "openclaw",
                "hermes",
                "opencode",
                "antigravity",
                "generic",
            ]
        );
    }

    #[test]
    fn cursor_target_should_use_the_verified_user_skill_directory() {
        let entry = registry_entry("cursor").expect("Cursor should be a built-in target");

        assert_eq!(entry.name, "Cursor");
        assert_eq!(entry.default_path, Some("~/.cursor/skills"));
        assert_eq!(entry.support, TargetSupport::Supported);
    }

    #[test]
    fn antigravity_target_should_use_the_verified_user_skill_directory() {
        let entry = registry_entry("antigravity").expect("Antigravity should be a built-in target");

        assert_eq!(entry.name, "Google Antigravity");
        assert_eq!(entry.default_path, Some("~/.gemini/config/skills"));
        assert_eq!(entry.support, TargetSupport::Supported);
    }

    #[test]
    fn antigravity_and_opencode_instruction_targets_resolve_to_verified_global_files() {
        let resolved =
            resolve_instruction_files(&["antigravity".to_owned(), "opencode".to_owned()])
                .expect("antigravity and opencode have verified global instruction files");

        assert_eq!(resolved.len(), 2);
        let antigravity = resolved
            .iter()
            .find(|dest| dest.logical_targets == vec!["antigravity"])
            .expect("antigravity destination should exist");
        assert!(
            antigravity.path.ends_with(".gemini/AGENTS.md"),
            "unexpected antigravity path: {}",
            antigravity.path.display()
        );
        let opencode = resolved
            .iter()
            .find(|dest| dest.logical_targets == vec!["opencode"])
            .expect("opencode destination should exist");
        assert!(
            opencode.path.ends_with("opencode/AGENTS.md"),
            "unexpected opencode path: {}",
            opencode.path.display()
        );
    }

    #[test]
    fn cursor_instruction_target_remains_fail_closed() {
        let error = resolve_instruction_files(&["cursor".to_owned()])
            .expect_err("cursor has no verified single global markdown instruction file");

        assert!(
            error
                .to_string()
                .contains("no verified native instruction-file mapping"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn link_hint_should_name_every_builtin() {
        // The hints told people to run
        // The target link hint once lagged behind the built-in registry, so the command Dalo prints
        // has to be derived from the registry, not maintained beside it.
        let ids = registry().iter().map(|entry| entry.id).collect::<Vec<_>>();

        assert_eq!(
            LINK_HINT_TARGETS,
            ids.join("|"),
            "the target link hint fell behind the registry"
        );
        assert!(
            crate::cli::AFTER_LONG_HELP
                .contains(&format!("dalo target link <{LINK_HINT_TARGETS}> [path]")),
            "the CLI long help fell behind the registry"
        );
    }

    #[test]
    fn registry_should_ship_only_verified_targets() {
        for entry in registry() {
            assert_eq!(
                entry.support,
                TargetSupport::Supported,
                "target `{}` ships an unverified support level",
                entry.id
            );
        }
    }

    #[test]
    fn registry_should_give_every_agent_target_a_default_path() {
        for entry in registry().iter().filter(|entry| entry.id != "generic") {
            assert!(
                entry.default_path.is_some(),
                "target `{}` ships without a default skill path",
                entry.id
            );
        }
    }

    #[test]
    fn link_target_should_dedupe_shared_physical_directory() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let shared_target = temp_dir.path().join("skills");
        store::init_store(store_root.clone(), false).expect("init should succeed");

        link_target(&store_root, "codex", Some(&shared_target), false)
            .expect("codex link should succeed");
        link_target(&store_root, "openclaw", Some(&shared_target), false)
            .expect("openclaw link should succeed");

        let state =
            store::read_state(&StorePaths::new(store_root)).expect("state should be readable");

        assert_eq!(state.targets.len(), 2);
        assert_eq!(state.materialization_dirs.len(), 1);
        assert_eq!(
            state.materialization_dirs[0].logical_targets,
            ["codex".to_owned(), "openclaw".to_owned()]
        );
    }

    #[test]
    fn link_target_should_report_stable_canonical_path_between_dry_run_and_real_run() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        // A symlinked parent means the not-yet-created leaf path differs from its
        // canonical form. Dry-run (which skips dir creation) must still report the
        // same canonical path the real run later persists.
        let real_parent = temp_dir.path().join("real");
        std::fs::create_dir_all(&real_parent).expect("real parent should be created");
        let linked_parent = temp_dir.path().join("linked");
        unix_fs::symlink(&real_parent, &linked_parent).expect("symlink should be created");
        let target = linked_parent.join("skills");

        let planned = link_target(&store_root, "codex", Some(&target), true)
            .expect("dry-run link should succeed");
        let applied = link_target(&store_root, "codex", Some(&target), false)
            .expect("real link should succeed");

        assert_eq!(planned.canonical_path, applied.canonical_path);
    }

    #[test]
    fn link_target_should_read_store_before_creating_target_dir() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("missing-store");
        let target = temp_dir.path().join("skills");

        let error = link_target(&store_root, "codex", Some(&target), false)
            .expect_err("link should require an initialized store");

        assert!(matches!(error, DaloError::StoreNotInitialized { .. }));
        assert!(!target.exists());
    }

    #[test]
    fn link_target_should_not_create_directory_when_metadata_merge_fails() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let shared_target = temp_dir.path().join("shared-skills");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root.clone());
        let state = conflicting_future_directory_state(temp_dir.path(), &shared_target);
        store::write_state_with_declared_targets(&paths, &state)
            .expect("conflicting future state should be written");

        let error = link_target(&store_root, "codex", Some(&shared_target), false)
            .expect_err("lossy metadata merge should block link");

        assert!(matches!(error, DaloError::StateMetadataConflict { .. }));
        assert!(!shared_target.exists());
        assert_eq!(
            store::read_state(&paths).expect("state should remain readable"),
            state
        );
    }

    #[test]
    fn link_target_cleanup_should_remove_new_empty_ancestors_only() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let existing_parent = temp_dir.path().join("existing");
        let target = existing_parent.join("new/deep/skills");
        fs::create_dir_all(&existing_parent).expect("existing parent should be created");

        let created = missing_target_directories(&target);
        fs::create_dir_all(&target).expect("target hierarchy should be created");
        remove_created_target_directories(&created);

        assert!(existing_parent.is_dir());
        assert!(!target.exists());
        assert!(!existing_parent.join("new").exists());
    }

    #[test]
    fn link_target_should_reject_a_broken_symlink_without_recording_state() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let target = temp_dir.path().join("broken-skills");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        std::os::unix::fs::symlink(temp_dir.path().join("missing"), &target)
            .expect("broken target symlink should be created");

        let error = link_target(&store_root, "codex", Some(&target), false)
            .expect_err("broken target symlink should be rejected");

        assert!(error.to_string().contains("not a directory"));
        assert!(
            store::read_state(&StorePaths::new(store_root))
                .expect("state should remain readable")
                .targets
                .is_empty()
        );
    }

    #[test]
    fn unlink_target_should_drop_unrelated_conflicting_directory_metadata() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        let shared_target = temp_dir.path().join("shared-skills");
        store::init_store(store_root.clone(), false).expect("init should succeed");
        let paths = StorePaths::new(store_root.clone());
        let state = conflicting_future_directory_state(temp_dir.path(), &shared_target);
        store::write_state_with_declared_targets(&paths, &state)
            .expect("conflicting future state should be written");

        let report = unlink_target(&store_root, "codex", false)
            .expect("unrelated metadata must not wedge target removal");
        let updated = store::read_state(&paths).expect("updated state should be readable");

        assert_eq!(report.status, TargetUnlinkStatus::Unlinked);
        assert!(updated.targets.iter().all(|target| target.id != "codex"));
        assert_eq!(updated.materialization_dirs.len(), 1);
        assert_eq!(updated.materialization_dirs[0].path, shared_target);
        assert_eq!(
            updated.materialization_dirs[0].logical_targets,
            ["claude".to_owned(), "openclaw".to_owned()]
        );
        assert!(
            !updated.materialization_dirs[0]
                .extra
                .contains_key("future_directory_field")
        );
    }

    #[test]
    fn unlink_target_dry_run_should_report_missing_for_unlinked_target() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");

        let report =
            unlink_target(&store_root, "codex", true).expect("dry-run unlink should inspect state");

        assert_eq!(report.status, TargetUnlinkStatus::Missing);
    }

    #[test]
    fn link_generic_should_require_path() {
        let temp_dir = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp_dir.path().join("store");
        store::init_store(store_root.clone(), false).expect("init should succeed");

        let error = link_target(&store_root, "generic", None, false)
            .expect_err("generic should require a path");

        assert_eq!(
            error.to_string(),
            "target `generic` requires an explicit path"
        );
    }

    fn conflicting_future_directory_state(root: &Path, shared_target: &Path) -> StateFile {
        let mut state = StateFile::empty();
        state.targets = vec![
            TargetState {
                id: "codex".to_owned(),
                path: root.join("old-codex"),
                canonical_path: root.join("old-codex"),
                enabled: true,
                extra: Default::default(),
            },
            TargetState {
                id: "claude".to_owned(),
                path: root.join("old-claude"),
                canonical_path: root.join("old-claude"),
                enabled: true,
                extra: Default::default(),
            },
            TargetState {
                id: "openclaw".to_owned(),
                path: root.join("old-openclaw"),
                canonical_path: root.join("old-openclaw"),
                enabled: true,
                extra: Default::default(),
            },
        ];
        state
            .rebuild_materialization_dirs()
            .expect("initial directories should rebuild");
        for (target_id, value) in [("claude", "claude value"), ("openclaw", "openclaw value")] {
            state
                .materialization_dirs
                .iter_mut()
                .find(|directory| directory.logical_targets == [target_id.to_owned()])
                .expect("target directory should exist")
                .extra
                .insert(
                    "future_directory_field".to_owned(),
                    toml::Value::String(value.to_owned()),
                );
        }
        for target in state
            .targets
            .iter_mut()
            .filter(|target| target.id != "codex")
        {
            target.path = shared_target.to_path_buf();
            target.canonical_path = shared_target.to_path_buf();
        }
        state
    }
}
