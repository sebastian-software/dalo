//! Offline installation of the assistant bundled with this Dalo binary.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::assistant_install::{self, InstallError, InstallStep};
use crate::error::{DaloError, DaloResult};
use crate::source::SourceKind;
use crate::store::{self, StorePaths};

/// Read-only state of the assistant supplied by the running executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssistantState {
    /// No store exists yet.
    MissingStore,
    /// The store has no bundled assistant.
    Missing,
    /// The complete installed bundle matches this binary.
    Current,
    /// An unmodified bundle differs from this binary's bundle.
    UpdateAvailable,
    /// Another installation occupies a discovered assistant slot.
    External,
    /// Inspection or safe replacement is blocked.
    Blocked,
}

/// Assistant freshness and delivery, without network access or mutations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssistantStatusReport {
    /// Selected store.
    pub store: PathBuf,
    /// Bundled local skill slot.
    pub skill_path: PathBuf,
    /// Bundle version supplied by this executable, not an upstream release check.
    pub version: String,
    /// Recorded installed version, when verified.
    pub installed_version: Option<String>,
    /// Bundle installation state.
    pub state: AssistantState,
    /// Explanation of an external or blocked installation.
    pub reason: Option<String>,
    /// Discovered assistant entries not owned as links to this local bundle.
    pub external_paths: Vec<PathBuf>,
    /// Enabled targets that do not currently read the local bundle through an owned link.
    pub undelivered_targets: Vec<String>,
    /// Verified owned assistant links, including companion-only agent folders.
    pub delivered_paths: Vec<PathBuf>,
    /// Suggested explicit next operation, if needed.
    pub next_command: Option<String>,
    /// Why this invocation could not update the installed, unmodified
    /// `dalo-mcp` skill to this binary's version; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Inspect the local bundle and bounded known agent folders, preserving errors
/// as a blocked report instead of treating unreadable content as absent.
pub fn status(paths: &StorePaths) -> AssistantStatusReport {
    let mut report = AssistantStatusReport {
        store: paths.root.clone(),
        skill_path: paths.local_skills_dir.join("dalo"),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        installed_version: None,
        state: AssistantState::MissingStore,
        reason: None,
        external_paths: Vec::new(),
        undelivered_targets: Vec::new(),
        delivered_paths: Vec::new(),
        next_command: None,
        warning: None,
    };
    if let Err(error) = inspect(paths, &mut report) {
        report.state = AssistantState::Blocked;
        report.reason = Some(error.to_string());
        report.next_command = None;
    }
    report
}

/// Whether an uninitialized store holds anything besides the reserved MCP
/// subtree and the optional `allowed` path. `dalo mcp init` may run before
/// `dalo init` and creates only a real `mcp/` directory; any other entry,
/// including an `mcp` file or symlink, still blocks first-run setup.
fn has_foreign_entries(root: &Path, allowed: Option<&Path>) -> DaloResult<bool> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if allowed.is_some_and(|allowed| entry.path() == allowed)
            || (entry.file_name() == "mcp" && entry.file_type()?.is_dir())
        {
            continue;
        }
        return Ok(true);
    }
    Ok(false)
}

fn inspect(paths: &StorePaths, report: &mut AssistantStatusReport) -> DaloResult<()> {
    let initialized = entry_exists(&paths.config_file)?;
    if !initialized && entry_exists(&paths.root)? {
        require_real_directory(&paths.root)?;
        if has_foreign_entries(&paths.root, None)? {
            return Err(blocked(
                "the store has content but no config; preserve and inspect it before setup",
            ));
        }
    }
    let state = if initialized {
        let state = store::read_state(paths)?;
        let installed = install(paths, true)?;
        report.installed_version = installed.previous_version;
        report.state = match installed.action {
            AssistantInstallAction::Install => AssistantState::Missing,
            AssistantInstallAction::Update => AssistantState::UpdateAvailable,
            AssistantInstallAction::Existing => AssistantState::Current,
        };
        state
    } else {
        store::StateFile::default()
    };
    let detection = crate::target::detect_targets(&paths.root)?;
    let mut candidates: BTreeSet<PathBuf> = detection
        .targets
        .into_iter()
        .filter_map(|target| target.path.map(|path| path.join("dalo")))
        .collect();
    // Older Codex installs and project-local skills can be managed by another
    // installer even when Dalo has not linked that location.
    if let Some(home) = std::env::var_os("CODEX_HOME") {
        candidates.insert(PathBuf::from(home).join("skills/dalo"));
    } else if let Some(home) = std::env::var_os("HOME") {
        candidates.insert(PathBuf::from(home).join(".codex/skills/dalo"));
    }
    for variable in ["CLAUDE_CONFIG_DIR", "OPENCODE_CONFIG_DIR"] {
        if let Some(directory) = std::env::var_os(variable) {
            candidates.insert(PathBuf::from(directory).join("skills/dalo"));
        }
    }
    if let Some(directory) = std::env::var_os("XDG_CONFIG_HOME") {
        candidates.insert(PathBuf::from(directory).join("opencode/skills/dalo"));
    }
    let cwd = std::env::current_dir()?;
    for relative in [
        ".agents/skills/dalo",
        ".claude/skills/dalo",
        ".codex/skills/dalo",
    ] {
        candidates.insert(cwd.join(relative));
    }
    let companion_links = read_companion_links(paths)?;
    let bundle_path = store::comparable_path(&report.skill_path);
    let owned_dalo_links: BTreeSet<PathBuf> = state
        .owned_skills
        .iter()
        .filter(|owned| {
            owned.slot_name == "dalo"
                || owned
                    .link_path
                    .file_name()
                    .is_some_and(|name| name == "dalo")
        })
        .filter(|owned| store::comparable_path(&owned.store_path) == bundle_path)
        .map(|owned| comparable_entry(&owned.link_path))
        .collect();
    let owns_bundle_link = |path: &Path| {
        let Ok(destination) = fs::read_link(path) else {
            return false;
        };
        let destination = if destination.is_absolute() {
            destination
        } else {
            path.parent().unwrap_or(path).join(destination)
        };
        if store::comparable_path(&destination) != bundle_path {
            return false;
        }
        let entry = comparable_entry(path);
        companion_links.links.contains(&entry) || owned_dalo_links.contains(&entry)
    };
    candidates.extend(companion_links.links.iter().cloned());
    for target in state.targets.iter().filter(|target| target.enabled) {
        let path = target.path.join("dalo");
        if !owns_bundle_link(&path) {
            report.undelivered_targets.push(target.id.clone());
        }
        candidates.insert(path);
    }
    for candidate in candidates {
        if owns_bundle_link(&candidate) {
            report.delivered_paths.push(comparable_entry(&candidate));
        } else if entry_exists(&candidate)? {
            report.external_paths.push(candidate);
        }
    }
    report.delivered_paths.sort();
    report.delivered_paths.dedup();
    if !report.external_paths.is_empty()
        && matches!(
            report.state,
            AssistantState::Missing | AssistantState::MissingStore
        )
    {
        report.state = AssistantState::External;
        report.reason = Some("An assistant already exists outside this store's bundled installation; keep its installer ownership and inspect it before switching.".to_owned());
    }
    let next = match report.state {
        AssistantState::MissingStore => Some("init"),
        AssistantState::Missing | AssistantState::UpdateAvailable => Some("assistant install"),
        AssistantState::Current if !report.undelivered_targets.is_empty() => Some("--dry-run sync"),
        AssistantState::Current
            if report.delivered_paths.is_empty()
                && !state.targets.iter().any(|target| target.enabled) =>
        {
            Some("target detect")
        }
        _ => None,
    };
    report.next_command = next.map(|command| store::dalo_command(&paths.root, command));
    Ok(())
}

fn comparable_entry(path: &Path) -> PathBuf {
    store::comparable_path(path.parent().unwrap_or(path)).join(path.file_name().unwrap_or_default())
}

const RECEIPT: &str = ".dalo-bundle.toml";
const RECEIPT_VERSION: u32 = 1;
const COMPANION_LINKS: &str = "assistant-links.toml";
const NOTICE_MARKER: &str = ".assistant-notice";

/// Whether this store is the default global store under `~/.dalo`.
///
/// Its companion links are the ones other stores see as an assistant installed
/// outside their own bundle, so only this store reports that state unprompted.
pub(crate) fn is_global_store(paths: &StorePaths) -> bool {
    store::expand_user_path(Path::new("~/.dalo"))
        .is_ok_and(|global| store::comparable_path(&global) == store::comparable_path(&paths.root))
}

/// Whether a normal invocation should print a standing blocked or external
/// assistant notice, recording that it did.
///
/// The notice is shown once per initialized store: `.assistant-notice` holds
/// the text last shown, so a different reason is shown again and the same one
/// stays quiet. An uninitialized store cannot remember anything, so a store
/// that does not exist yet stays quiet until `init` creates it, while an
/// existing directory without config keeps reporting why setup is blocked.
/// A marker that is not a regular file is preserved and never followed.
pub(crate) fn take_standing_notice(paths: &StorePaths, notice: &str) -> bool {
    match fs::symlink_metadata(&paths.config_file) {
        Ok(metadata) if metadata.is_file() => {}
        _ => return entry_exists(&paths.root).unwrap_or(true),
    }
    let marker = paths.root.join(NOTICE_MARKER);
    match fs::symlink_metadata(&marker) {
        Ok(metadata) if metadata.is_file() => {
            if fs::read_to_string(&marker).is_ok_and(|shown| shown.trim_end() == notice) {
                return false;
            }
        }
        Ok(_) => return true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return true,
    }
    // Remembering is a convenience; a read-only or busy store still shows the
    // notice and simply shows it again next time.
    let _ = write_notice_marker(&marker, notice);
    true
}

/// Forget a recorded standing notice once the assistant no longer needs one,
/// so a later blocked or external state is reported again.
pub(crate) fn clear_standing_notice(paths: &StorePaths) {
    let marker = paths.root.join(NOTICE_MARKER);
    if fs::symlink_metadata(&marker).is_ok_and(|metadata| metadata.is_file()) {
        let _ = fs::remove_file(marker);
    }
}

fn write_notice_marker(marker: &Path, notice: &str) -> DaloResult<()> {
    use std::io::Write;
    let parent = marker.parent().unwrap_or(marker);
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(format!("{notice}\n").as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(marker).map_err(|error| error.error)?;
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompanionLinks {
    schema_version: u32,
    links: BTreeSet<PathBuf>,
}

fn read_companion_links(paths: &StorePaths) -> DaloResult<CompanionLinks> {
    let path = paths.root.join(COMPANION_LINKS);
    if !entry_exists(&path)? {
        return Ok(CompanionLinks {
            schema_version: 1,
            ..Default::default()
        });
    }
    if !fs::symlink_metadata(&path)?.file_type().is_file() {
        return Err(blocked(
            "assistant-links.toml must be a regular owned receipt",
        ));
    }
    let receipt: CompanionLinks = toml::from_str(&fs::read_to_string(&path)?)
        .map_err(|error| blocked(format!("invalid assistant link receipt: {error}")))?;
    if receipt.schema_version != 1 {
        return Err(blocked(format!(
            "unsupported assistant link receipt schema {}",
            receipt.schema_version
        )));
    }
    Ok(receipt)
}

/// Bootstrap only the packaged companion on ordinary use. Detected folders
/// receive this skill without becoming targets for any other managed content.
///
/// Returns the state before and after setup, so callers can report only what
/// this invocation changed.
pub(crate) fn on_use(
    paths: &StorePaths,
    discover: bool,
) -> DaloResult<(AssistantStatusReport, AssistantStatusReport)> {
    let before = status(paths);
    on_use_from(paths, discover, &before).map(|after| (before, after))
}

fn on_use_from(
    paths: &StorePaths,
    discover: bool,
    before: &AssistantStatusReport,
) -> DaloResult<AssistantStatusReport> {
    if matches!(
        before.state,
        AssistantState::External | AssistantState::Blocked
    ) {
        return Ok(before.clone());
    }
    // In steady state, check read-only whether any companion link or optional
    // `dalo-mcp` update is needed so ordinary commands never contend on the
    // exclusive store lock or re-run inspection unnecessarily.
    if before.state == AssistantState::Current {
        let delivered: BTreeSet<PathBuf> = before
            .delivered_paths
            .iter()
            .map(|path| comparable_entry(path))
            .collect();
        let mcp_needs_update = paths.local_skills_dir.join(MCP_SLOT).exists()
            && install_bundle_using(
                paths,
                MCP_SLOT,
                true,
                env!("CARGO_PKG_VERSION"),
                MCP_FILES,
                |_, _| Ok(()),
            )
            .is_ok_and(|report| report.action == AssistantInstallAction::Update);
        let mut target_needs_link = false;
        if !mcp_needs_update {
            let targets = crate::target::detect_targets(&paths.root)?;
            for target in targets
                .targets
                .into_iter()
                .filter(|target| target.exists && (discover || target.linked))
            {
                let Some(directory) = target.path else {
                    continue;
                };
                if !fs::metadata(&directory)?.is_dir() {
                    continue;
                }
                let link = fs::canonicalize(directory)?.join("dalo");
                if !delivered.contains(&link) {
                    target_needs_link = true;
                    break;
                }
            }
        }
        if !mcp_needs_update && !target_needs_link {
            return Ok(before.clone());
        }
    }
    if before.state == AssistantState::MissingStore {
        fs::create_dir_all(&paths.root)?;
    }
    // Companion setup is best-effort on ordinary commands: if another command
    // holds the store lock, skip quietly instead of waiting out the retry
    // ladder or recording a transient lock warning.
    let Some(_lock) = store::StoreLock::try_acquire(paths)? else {
        return Ok(before.clone());
    };
    if !entry_exists(&paths.config_file)? {
        require_real_directory(&paths.root)?;
        if has_foreign_entries(&paths.root, Some(&paths.lock_guard_file))? {
            return Err(blocked(
                "the uninitialized store has unexpected content; inspect it before first-use setup",
            ));
        }
        store::init_store(paths.root.clone(), false)?;
    }
    let mut report = if before.state == AssistantState::Current {
        AssistantStatusReport {
            warning: refresh_mcp(paths),
            ..before.clone()
        }
    } else {
        prepare_automatic(paths)
    };
    if report.state != AssistantState::Current {
        return Ok(report);
    }
    deliver_companion_links_locked(paths, discover, before.state, &mut report)?;
    Ok(report)
}

/// Prepare the bundled assistant during an explicit setup or delivery command
/// (`init` or `sync`) while the caller already holds the store lock.
///
/// When `discover` is true (the default global store), also delivers companion
/// symlinks into existing agent skill directories without linking those targets
/// for any other managed skills.
pub(crate) fn prepare_automatic_with_companions(
    paths: &StorePaths,
    discover: bool,
) -> AssistantStatusReport {
    let before = status(paths);
    let mut report = prepare_automatic(paths);
    if !discover || report.state != AssistantState::Current {
        return report;
    }
    if let Err(error) = deliver_companion_links_locked(paths, discover, before.state, &mut report) {
        report.state = AssistantState::Blocked;
        report.next_command = None;
        report.reason = Some(error.to_string());
    }
    report
}

fn deliver_companion_links_locked(
    paths: &StorePaths,
    discover: bool,
    before_state: AssistantState,
    report: &mut AssistantStatusReport,
) -> DaloResult<()> {
    // Validate persisted state before creating links. No source or approval
    // snapshot is rebuilt or acknowledged by companion-only setup. A missing
    // `lock.toml` that `sync` is about to rebuild is not an uninitialized store.
    store::read_user_lock_or_rebuild_baseline(paths)?;
    let mut receipt = read_companion_links(paths)?;
    let targets = crate::target::detect_targets(&paths.root)?;
    let mut conflicts = Vec::new();
    let mut linked_any = false;
    for target in targets
        .targets
        .into_iter()
        .filter(|target| target.exists && (discover || target.linked))
    {
        let Some(directory) = target.path else {
            continue;
        };
        if !fs::metadata(&directory)?.is_dir() {
            continue;
        }
        let link = fs::canonicalize(directory)?.join("dalo");
        if report
            .delivered_paths
            .iter()
            .any(|path| comparable_entry(path) == link)
        {
            continue;
        }
        if entry_exists(&link)? {
            conflicts.push(link);
            continue;
        }
        std::os::unix::fs::symlink(&report.skill_path, &link)?;
        receipt.links.insert(link.clone());
        if let Err(error) = store::write_toml_atomic(&paths.root.join(COMPANION_LINKS), &receipt) {
            // Only undo the link this attempt created, and only while it still
            // points to this bundle. Preserve anything that replaced it.
            if fs::read_link(&link).is_ok_and(|target| target == report.skill_path) {
                fs::remove_file(&link)?;
            }
            return Err(error);
        }
        report.delivered_paths.push(link);
        linked_any = true;
    }
    if linked_any || !conflicts.is_empty() || before_state != AssistantState::Current {
        *report = AssistantStatusReport {
            warning: report.warning.take(),
            ..status(paths)
        };
    }
    if !conflicts.is_empty() {
        report.state = AssistantState::Blocked;
        report.next_command = None;
        report.reason = Some(format!(
            "existing assistant entries were preserved: {}",
            conflicts
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

/// The files of a bundled skill: each path relative to `skills/<slot>/`,
/// with its contents embedded at build time.
macro_rules! skill_files {
    ($slot:literal, [$($file:literal),+ $(,)?]) => {
        &[$(($file, include_str!(concat!("../skills/", $slot, "/", $file)))),+]
    };
}

const FILES: &[(&str, &str)] = skill_files!(
    "dalo",
    [
        "SKILL.md",
        "agents/openai.yaml",
        "references/inventory.md",
        "references/setup.md",
        "references/migration.md",
        "references/maintenance.md",
    ]
);

/// Slot of the `dalo-mcp` skill. It is installed into the local source like
/// the assistant, but only on request (`dalo mcp assistant install`), and
/// `dalo sync` links it into targets like any other local skill.
pub(crate) const MCP_SLOT: &str = "dalo-mcp";

const MCP_FILES: &[(&str, &str)] = skill_files!(
    "dalo-mcp",
    [
        "SKILL.md",
        "agents/openai.yaml",
        "references/setup.md",
        "references/adoption.md",
        "references/sources-and-approval.md",
        "references/auth-and-logins.md",
        "references/conflicts-and-drift.md",
        "references/uninstall.md",
        "references/troubleshooting.md",
    ]
);

/// Install or update the `dalo-mcp` skill in the local source, with the same
/// receipt and recovery rules as the assistant. The caller holds the
/// exclusive store lock of `paths` for a write: `dalo mcp assistant install`
/// takes the core [`store::StoreLock`] before it calls this, not the shared
/// lock other `dalo mcp` commands take. A dry run needs no lock.
pub(crate) fn install_mcp(paths: &StorePaths, dry_run: bool) -> DaloResult<AssistantInstallReport> {
    store::read_config(paths)?;
    finish_removal(paths, MCP_SLOT, dry_run)?;
    let version = env!("CARGO_PKG_VERSION");
    install_bundle_using(paths, MCP_SLOT, dry_run, version, MCP_FILES, publish)
}

/// Remove the unmodified `dalo-mcp` skill from the local source and return
/// its recorded version; `None` when it is absent. A modified or foreign
/// slot is refused. The next `dalo sync` withdraws its links. The caller
/// holds the exclusive store lock of `paths` for a removal, like
/// [`install_mcp`]; a dry run needs no lock.
///
/// The slot is first moved out of source discovery into
/// `.assistant-removing-dalo-mcp` in the store root, checked there against
/// its receipt again, and only then deleted. An interrupted removal leaves
/// that directory, which the next install or uninstall deletes first while
/// everything in it still matches its receipt, and keeps otherwise.
pub(crate) fn uninstall_mcp(paths: &StorePaths, dry_run: bool) -> DaloResult<Option<String>> {
    uninstall_bundle_using(paths, MCP_SLOT, dry_run, publish)
}

fn uninstall_bundle_using(
    paths: &StorePaths,
    slot: &str,
    dry_run: bool,
    mut move_out: impl FnMut(&Path, &Path) -> DaloResult<()>,
) -> DaloResult<Option<String>> {
    store::read_config(paths)?;
    finish_removal(paths, slot, dry_run)?;
    let skill_path = paths.local_skills_dir.join(slot);
    let Some(receipt) = read_existing(&skill_path, slot)? else {
        return Ok(None);
    };
    if dry_run {
        return Ok(Some(receipt.dalo_version));
    }
    let removal = removal_directory(paths, slot);
    move_out(&skill_path, &removal)?;
    // A change made between the check above and the move went along with the
    // slot. Such a slot goes back where it was, and nothing is deleted.
    if !matches!(read_existing(&removal, slot), Ok(Some(moved)) if moved == receipt) {
        if let Err(error) = publish(&removal, &skill_path) {
            return Err(blocked(format!(
                "the {slot} skill changed during its removal and could not be moved back: {error}; it is preserved at `{}`; move it back to `{}` yourself; install and uninstall refuse while it is there",
                removal.display(),
                skill_path.display()
            )));
        }
        return Err(blocked(format!(
            "the {slot} skill at `{}` changed during its removal; it was left in place and nothing was deleted",
            skill_path.display()
        )));
    }
    delete_removal(&removal)?;
    Ok(Some(receipt.dalo_version))
}

/// Where a removal of `slot` moves the slot before deleting it, beside the
/// installation transaction and outside source discovery.
fn removal_directory(paths: &StorePaths, slot: &str) -> PathBuf {
    paths.root.join(format!(".assistant-removing-{slot}"))
}

/// The directory an interrupted removal of the `dalo-mcp` skill left behind,
/// if any. Only a real directory counts: a symlink, file or other entry with
/// that name is refused as blocked and left alone. Nothing is changed.
pub(crate) fn mcp_pending_removal(paths: &StorePaths) -> DaloResult<Option<PathBuf>> {
    pending_removal(paths, MCP_SLOT)
}

fn pending_removal(paths: &StorePaths, slot: &str) -> DaloResult<Option<PathBuf>> {
    let removal = removal_directory(paths, slot);
    if !entry_exists(&removal)? {
        return Ok(None);
    }
    if !fs::symlink_metadata(&removal)?.is_dir() {
        return Err(blocked(format!(
            "`{}` is not the directory an interrupted removal of the {slot} skill leaves; preserve it and move it out of the store before retrying",
            removal.display()
        )));
    }
    Ok(Some(removal))
}

/// Finish an interrupted removal of `slot` by deleting what it left behind,
/// but only when everything left still matches the receipt it carries. A
/// leftover that holds a change, an unrecorded entry, or no readable receipt
/// next to other content is blocked and kept: it can be an edit that moved
/// with the slot just before a crash, or a changed slot that could not be
/// moved back. A dry run checks the leftover the same way and changes
/// nothing.
fn finish_removal(paths: &StorePaths, slot: &str, dry_run: bool) -> DaloResult<()> {
    let Some(removal) = pending_removal(paths, slot)? else {
        return Ok(());
    };
    if !removal_is_unmodified(&removal) {
        return Err(blocked(format!(
            "an interrupted removal of the {slot} skill left `{}`, and its content no longer matches its receipt; it may hold changes, so it was kept; recover what you need from it and move it out of the store before retrying",
            removal.display()
        )));
    }
    if !dry_run {
        delete_removal(&removal)?;
    }
    Ok(())
}

/// Whether every entry left in a removal directory is recorded, unchanged,
/// in the receipt the directory carries. This is the receipt comparison of
/// the removal itself, applied to what a deletion interrupted by
/// [`delete_removal`] can leave: a complete tree or a part of it with the
/// receipt still in place, or an empty directory once the receipt is gone.
/// Every doubt, including an unreadable entry, counts as modified.
fn removal_is_unmodified(removal: &Path) -> bool {
    let receipt_path = removal.join(RECEIPT);
    if !entry_exists(&receipt_path).unwrap_or(true) {
        return fs::read_dir(removal).is_ok_and(|mut entries| entries.next().is_none());
    }
    if !fs::symlink_metadata(&receipt_path).is_ok_and(|metadata| metadata.is_file()) {
        return false;
    }
    let Ok(receipt) = fs::read_to_string(&receipt_path)
        .map_err(DaloError::from)
        .and_then(|text| {
            toml::from_str::<BundleReceipt>(&text).map_err(|error| blocked(error.to_string()))
        })
    else {
        return false;
    };
    let mut entries = BTreeMap::new();
    receipt.schema_version == RECEIPT_VERSION
        && snapshot(removal, removal, &mut entries).is_ok()
        && entries
            .iter()
            .all(|(path, entry)| receipt.entries.get(path) == Some(entry))
}

/// Delete a verified removal directory with its receipt last, so that an
/// interruption leaves only recorded entries beside the receipt, which the
/// next install or uninstall can verify and finish.
fn delete_removal(removal: &Path) -> DaloResult<()> {
    for entry in fs::read_dir(removal)? {
        let entry = entry?;
        if entry.file_name() == RECEIPT {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    if entry_exists(&removal.join(RECEIPT))? {
        fs::remove_file(removal.join(RECEIPT))?;
    }
    fs::remove_dir(removal)?;
    Ok(())
}

/// Bring an installed, unmodified `dalo-mcp` skill to this binary's version
/// under the caller's store lock. Only a failure of that update returns a
/// warning. A missing, blocked or modified skill stays silent here, so an
/// edited skill does not warn on every core write; `dalo mcp assistant
/// status` reports it.
fn refresh_mcp(paths: &StorePaths) -> Option<String> {
    refresh_mcp_using(paths, publish)
}

fn refresh_mcp_using(
    paths: &StorePaths,
    publish: impl FnMut(&Path, &Path) -> DaloResult<()>,
) -> Option<String> {
    let version = env!("CARGO_PKG_VERSION");
    let update = paths.local_skills_dir.join(MCP_SLOT).exists()
        && install_bundle_using(paths, MCP_SLOT, true, version, MCP_FILES, |_, _| Ok(()))
            .is_ok_and(|report| report.action == AssistantInstallAction::Update);
    if !update {
        return None;
    }
    let error = install_bundle_using(paths, MCP_SLOT, false, version, MCP_FILES, publish).err()?;
    Some(format!(
        "the installed {MCP_SLOT} skill could not be updated to Dalo {version}: {error}; inspect it with `dalo mcp assistant status`"
    ))
}

/// Outcome of preparing the assistant in the local source.
#[derive(Debug, Serialize)]
pub struct AssistantInstallReport {
    /// Store used by this operation.
    pub store: PathBuf,
    /// Skill directory in the local source.
    pub skill_path: PathBuf,
    /// Dalo release that supplies this bundle.
    pub version: String,
    /// Previously installed bundle release, if any.
    pub previous_version: Option<String>,
    /// Intended change; `dry_run` determines whether it was applied.
    pub action: AssistantInstallAction,
    /// Whether the command only inspected and planned.
    pub dry_run: bool,
    /// Preview target changes before syncing the whole store.
    pub next_command: String,
}

/// Change to the bundled assistant's local source directory.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssistantInstallAction {
    /// Install into an unoccupied local slot.
    Install,
    /// Replace a verified, unmodified earlier bundle.
    Update,
    /// The binary's bundle is already present.
    Existing,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BundleReceipt {
    schema_version: u32,
    dalo_version: String,
    entries: BTreeMap<PathBuf, BundleEntry>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BundleEntry {
    kind: String,
    executable: bool,
    sha256: String,
}

/// Install the embedded assistant into the initialized store's local source.
///
/// This does not link targets, fetch sources, commit local work, or run sync.
/// Existing bundles are replaced only when their complete tree still matches
/// their versioned receipt. Interrupted transactions are retained for recovery.
pub fn install(paths: &StorePaths, dry_run: bool) -> DaloResult<AssistantInstallReport> {
    install_bundle(paths, "dalo", dry_run, env!("CARGO_PKG_VERSION"), FILES)
}

fn install_bundle(
    paths: &StorePaths,
    slot: &str,
    dry_run: bool,
    version: &str,
    files: &[(&str, &str)],
) -> DaloResult<AssistantInstallReport> {
    store::read_config(paths)?;
    let _lock = if dry_run {
        None
    } else {
        Some(store::StoreLock::acquire(paths)?)
    };
    install_bundle_using(paths, slot, dry_run, version, files, publish)
}

/// Whether ordinary setup should prepare the bundled skill. Explicit assistant
/// installation remains available when automatic setup is disabled.
pub(crate) fn automatic_setup_enabled() -> bool {
    !std::env::var("DALO_ASSISTANT_CHECK").is_ok_and(|value| value.eq_ignore_ascii_case("never"))
}

/// Prepare the bundle during a write operation, under the caller's store lock.
/// A blocked assistant is advisory: the requested store operation can still
/// succeed, and its report explains why conversational setup needs attention.
/// A failed update of the `dalo-mcp` skill travels as the report's warning.
pub(crate) fn prepare_automatic(paths: &StorePaths) -> AssistantStatusReport {
    prepare_automatic_with(paths, refresh_mcp)
}

fn prepare_automatic_with(
    paths: &StorePaths,
    refresh: impl FnOnce(&StorePaths) -> Option<String>,
) -> AssistantStatusReport {
    let warning = refresh(paths);
    AssistantStatusReport {
        warning,
        ..prepare_bundle(paths)
    }
}

fn prepare_bundle(paths: &StorePaths) -> AssistantStatusReport {
    let mut report = status(paths);
    if matches!(
        report.state,
        AssistantState::Current
            | AssistantState::External
            | AssistantState::Blocked
            | AssistantState::MissingStore
    ) {
        return report;
    }
    // While `sync` rebuilds a missing lock there is no recorded ownership to
    // honor; the live resolution below still checks every configured source.
    let previous = match store::read_user_lock_or_rebuild_baseline(paths) {
        Ok(lock) => lock,
        Err(error) => {
            report.state = AssistantState::Blocked;
            report.next_command = None;
            report.reason = Some(error.to_string());
            return report;
        }
    };
    if report.state == AssistantState::Missing {
        let owns_other_assistant = previous
            .active_skills
            .iter()
            .chain(&previous.pending_approval_skills)
            .chain(&previous.unlinked_skills)
            .any(|skill| skill.slot_name == "dalo" && skill.source_ref != "local:dalo");
        let other_source = (|| -> DaloResult<bool> {
            let config = store::read_config(paths)?;
            if !config
                .sources
                .iter()
                .any(|source| source.enabled && source.id != "local")
            {
                return Ok(false);
            }
            let approvals = store::read_approvals(paths)?;
            let live = crate::resolver::resolve_from_config(&config, approvals.approvals);
            if live.scans.iter().any(|scan| scan.inventory.is_none()) {
                return Err(blocked(
                    "a source could not be inspected for an existing dalo skill; resolve its inventory before automatic assistant setup",
                ));
            }
            Ok(live
                .resolution
                .active_skills
                .iter()
                .chain(&live.resolution.pending_approval_skills)
                .chain(
                    live.resolution
                        .unlinked_skills
                        .iter()
                        .map(|skill| &skill.skill),
                )
                .any(|skill| skill.slot_name == "dalo" && skill.source_id != "local"))
        })();
        match other_source {
            Ok(other) if owns_other_assistant || other => {
                report.state = AssistantState::External;
                report.next_command = None;
                report.reason = Some("another source already supplies a dalo skill; keep its source ownership and inspect it before switching".to_owned());
                return report;
            }
            Err(error) => {
                report.state = AssistantState::Blocked;
                report.next_command = None;
                report.reason = Some(error.to_string());
                return report;
            }
            Ok(_) => {}
        }
    }
    if matches!(
        report.state,
        AssistantState::Missing | AssistantState::UpdateAvailable
    ) && let Err(error) = install_bundle_using(
        paths,
        "dalo",
        false,
        env!("CARGO_PKG_VERSION"),
        FILES,
        publish,
    ) {
        report.state = AssistantState::Blocked;
        report.next_command = None;
        report.reason = Some(error.to_string());
        return report;
    }
    status(paths)
}

/// Complete only assistant delivery to a newly linked target. The caller holds
/// the store lock; no source refresh, general sync, or approval changes occur.
pub(crate) fn setup_target(paths: &StorePaths, target: &str) -> AssistantStatusReport {
    let before_state = status(paths).state;
    let mut report = prepare_automatic(paths);
    if report.state != AssistantState::Current {
        return report;
    }
    // Even a symlink to this bundle can belong to a different installer. Do
    // not adopt it, or replace a different Dalo-managed skill in this slot.
    let result = store::read_state(paths).map(|state| {
        state.targets.iter().any(|entry| {
            entry.id == target
                && report.external_paths.iter().any(|external| {
                    comparable_entry(external) == comparable_entry(&entry.path.join("dalo"))
                })
        })
    });
    match result {
        Ok(true) => {
            report.state = AssistantState::Blocked;
            report.next_command = None;
            report.reason = Some("the target's dalo slot belongs to another installation; preserve it and inspect `dalo assistant status` before switching".to_owned());
            return report;
        }
        Err(error) => {
            report.state = AssistantState::Blocked;
            report.next_command = None;
            report.reason = Some(error.to_string());
            return report;
        }
        Ok(false) => {}
    }
    match crate::materialize::materialize_assistant(paths, target) {
        Ok(operations) => {
            report = AssistantStatusReport {
                warning: report.warning.take(),
                ..status(paths)
            };
            if let Some(blocked) = operations.iter().find(|operation| {
                operation.status == crate::materialize::MaterializeOperationStatus::Blocked
                    || operation.kind == crate::materialize::MaterializeOperationKind::Keep
            }) {
                report.state = AssistantState::Blocked;
                report.next_command = None;
                report.reason = blocked.reason.clone();
            } else if let Err(error) =
                deliver_companion_links_locked(paths, false, before_state, &mut report)
            {
                report.state = AssistantState::Blocked;
                report.next_command = None;
                report.reason = Some(error.to_string());
            }
        }
        Err(error) => {
            report.state = AssistantState::Blocked;
            report.next_command = None;
            report.reason = Some(error.to_string());
        }
    }
    report
}

fn install_bundle_using(
    paths: &StorePaths,
    slot: &str,
    dry_run: bool,
    version: &str,
    files: &[(&str, &str)],
    mut publish: impl FnMut(&Path, &Path) -> DaloResult<()>,
) -> DaloResult<AssistantInstallReport> {
    let config = store::read_config(paths)?;
    if !config.sources.iter().any(|source| {
        source.id == "local"
            && source.kind == SourceKind::Local
            && source.enabled
            && source.namespace.is_none()
            && source.subpath.is_none()
            && store::comparable_path(&source.path) == store::comparable_path(&paths.local_dir)
    }) {
        return Err(blocked(format!(
            "the {} requires the enabled, unnamespaced local source at this store's local directory",
            bundle_label(slot)
        )));
    }
    require_real_directory(&paths.local_dir)?;
    require_real_directory(&paths.local_skills_dir)?;
    let skill_path = paths.local_skills_dir.join(slot);
    let transaction = paths.root.join(if slot == "dalo" {
        ".assistant-installing".to_owned()
    } else {
        format!(".assistant-installing-{slot}")
    });
    if entry_exists(&transaction)? {
        return Err(blocked(format!(
            "an interrupted {} installation exists at `{}`; inspect its `previous` and `new` directories and recover them before retrying",
            bundle_label(slot),
            transaction.display()
        )));
    }
    let previous = read_existing(&skill_path, slot)?;
    let desired = bundle_receipt(version, files);
    let action = match &previous {
        Some(receipt) if *receipt == desired => AssistantInstallAction::Existing,
        Some(_) => AssistantInstallAction::Update,
        None => AssistantInstallAction::Install,
    };
    let report = AssistantInstallReport {
        store: paths.root.clone(),
        skill_path: skill_path.clone(),
        version: version.to_owned(),
        previous_version: previous
            .as_ref()
            .map(|receipt| receipt.dalo_version.clone()),
        action,
        dry_run,
        next_command: store::dalo_command(&paths.root, "--dry-run sync"),
    };
    if dry_run || report.action == AssistantInstallAction::Existing {
        return Ok(report);
    }

    // Keep staging outside source discovery. A killed process leaves recovery
    // data here; a subsequent invocation refuses to guess which copy to keep.
    fs::create_dir(&transaction)?;
    let staging = transaction.join("new");
    let prepare = (|| -> DaloResult<()> {
        fs::create_dir(&staging)?;
        for (relative, content) in files {
            assistant_install::write_file(&staging, relative, content.as_bytes())?;
        }
        store::write_toml_atomic(&staging.join(RECEIPT), &desired)?;
        if read_existing(&skill_path, slot)? != previous {
            return Err(blocked(format!(
                "the {} changed during installation; retry after reviewing those changes",
                bundle_label(slot)
            )));
        }
        Ok(())
    })();
    if let Err(error) = prepare {
        fs::remove_dir_all(&transaction)?;
        return Err(error);
    }

    let backup = transaction.join("previous");
    let result = assistant_install::install(
        &staging,
        &skill_path,
        previous.as_ref().map(|_| backup.as_path()),
        |step| match step {
            InstallStep::VerifyBackup(moved) => {
                if read_existing(moved, slot)? != previous {
                    return Err(blocked(format!(
                        "the previous {} changed before replacement; preserving those changes",
                        bundle_label(slot)
                    )));
                }
                Ok(())
            }
            InstallStep::Backup(from, to)
            | InstallStep::Publish(from, to)
            | InstallStep::Restore(from, to) => publish(from, to),
        },
    );
    match result {
        Err(InstallError::Backup(error)) => Err(error),
        Err(InstallError::Restore { failure, recovery }) => Err(blocked(format!(
            "{} installation failed: {failure}; recovery could not restore `{}`: {recovery}; the previous bundle remains at `{}`",
            bundle_label(slot),
            skill_path.display(),
            backup.display()
        ))),
        Err(InstallError::Publish(error)) => {
            fs::remove_dir_all(&transaction)?;
            Err(error)
        }
        Ok(()) => {
            fs::remove_dir_all(&transaction)?;
            Ok(report)
        }
    }
}

fn publish(from: &Path, to: &Path) -> DaloResult<()> {
    assistant_install::rename_noreplace(from, to)?;
    Ok(())
}

/// The bundle a slot holds, as messages name it: the assistant for the `dalo`
/// slot, the skill of that name for any other slot.
fn bundle_label(slot: &str) -> String {
    if slot == "dalo" {
        "assistant".to_owned()
    } else {
        format!("{slot} skill")
    }
}

/// The verified receipt of the bundle at `path`, which belongs to `slot`.
fn read_existing(path: &Path, slot: &str) -> DaloResult<Option<BundleReceipt>> {
    if !entry_exists(path)? {
        return Ok(None);
    }
    require_real_directory(path)?;
    let receipt_path = path.join(RECEIPT);
    if !fs::symlink_metadata(&receipt_path).is_ok_and(|metadata| metadata.is_file()) {
        return Err(blocked(format!(
            "`{}` is not a recorded bundled {}; preserve it and resolve the local {slot} slot before installing",
            path.display(),
            bundle_label(slot)
        )));
    }
    let receipt: BundleReceipt =
        toml::from_str(&fs::read_to_string(&receipt_path)?).map_err(|error| {
            DaloError::FileParse {
                path: receipt_path.clone(),
                reason: error.to_string(),
            }
        })?;
    if receipt.schema_version != RECEIPT_VERSION {
        return Err(blocked(format!(
            "unsupported assistant receipt schema {} at `{}`; use a compatible Dalo version",
            receipt.schema_version,
            receipt_path.display()
        )));
    }
    let mut entries = BTreeMap::new();
    snapshot(path, path, &mut entries)?;
    if entries != receipt.entries {
        return Err(blocked(format!(
            "the bundled {} at `{}` has local changes; preserve or move your complete customized skill before installing another bundle",
            bundle_label(slot),
            path.display()
        )));
    }
    Ok(Some(receipt))
}

fn snapshot(
    root: &Path,
    directory: &Path,
    entries: &mut BTreeMap<PathBuf, BundleEntry>,
) -> DaloResult<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .expect("entries remain under the snapshot root");
        if relative == Path::new(RECEIPT) {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)?;
        let value = if metadata.is_dir() {
            snapshot(root, &path, entries)?;
            directory_entry()
        } else if metadata.is_file() {
            file_entry(
                &fs::read(&path)?,
                metadata.permissions().mode() & 0o111 != 0,
            )
        } else {
            return Err(blocked(format!(
                "the assistant contains a symlink or special entry at `{}`; preserve local changes before updating",
                path.display()
            )));
        };
        entries.insert(relative.to_path_buf(), value);
    }
    Ok(())
}

fn bundle_receipt(version: &str, files: &[(&str, &str)]) -> BundleReceipt {
    let mut entries = BTreeMap::new();
    for (name, content) in files {
        let path = Path::new(name);
        entries.insert(path.to_path_buf(), file_entry(content.as_bytes(), false));
        for parent in path
            .ancestors()
            .skip(1)
            .filter(|path| !path.as_os_str().is_empty())
        {
            entries.insert(parent.to_path_buf(), directory_entry());
        }
    }
    BundleReceipt {
        schema_version: RECEIPT_VERSION,
        dalo_version: version.to_owned(),
        entries,
    }
}

fn directory_entry() -> BundleEntry {
    BundleEntry {
        kind: "directory".to_owned(),
        executable: false,
        sha256: String::new(),
    }
}

fn file_entry(content: &[u8], executable: bool) -> BundleEntry {
    let sha256 = Sha256::digest(content)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    BundleEntry {
        kind: "file".to_owned(),
        executable,
        sha256,
    }
}

fn require_real_directory(path: &Path) -> DaloResult<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(blocked(format!(
            "`{}` must be a real directory; no symlink or file will be replaced",
            path.display()
        )));
    }
    Ok(())
}

fn entry_exists(path: &Path) -> DaloResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn blocked(reason: impl Into<String>) -> DaloError {
    DaloError::StateError {
        reason: reason.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn store() -> (tempfile::TempDir, StorePaths) {
        let temporary = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temporary.path().join("store"));
        store::init_store(paths.root.clone(), false).unwrap();
        (temporary, paths)
    }

    #[test]
    fn updates_only_verified_bundles_and_does_not_rewrite_an_identical_install() {
        let (_temporary, paths) = store();
        let old = [
            ("SKILL.md", "# Original"),
            ("references/old.md", "Old reference"),
        ];
        let first = install_bundle(&paths, "dalo", false, "0.1.0", &old).unwrap();
        assert_eq!(first.action, AssistantInstallAction::Install);
        let old_receipt = fs::read(first.skill_path.join(RECEIPT)).unwrap();
        let preview = install(&paths, true).unwrap();
        assert_eq!(preview.action, AssistantInstallAction::Update);
        assert_eq!(
            fs::read(first.skill_path.join(RECEIPT)).unwrap(),
            old_receipt
        );
        let updated = install(&paths, false).unwrap();
        assert_eq!(updated.previous_version.as_deref(), Some("0.1.0"));
        assert!(!updated.skill_path.join("references/old.md").exists());
        for (relative, contents) in FILES {
            assert_eq!(
                fs::read_to_string(updated.skill_path.join(relative)).unwrap(),
                *contents
            );
        }
        let modified = fs::metadata(updated.skill_path.join(RECEIPT))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(
            install(&paths, false).unwrap().action,
            AssistantInstallAction::Existing
        );
        assert_eq!(
            fs::metadata(updated.skill_path.join(RECEIPT))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        assert!(!paths.root.join(".assistant-installing").exists());
    }

    #[test]
    fn preserves_modified_files_added_directories_permissions_and_symlinks() {
        for change in ["file", "extra", "directory", "executable", "symlink"] {
            let (_temporary, paths) = store();
            let directory = install(&paths, false).unwrap().skill_path;
            match change {
                "file" => fs::write(directory.join("SKILL.md"), "My changes").unwrap(),
                "extra" => fs::write(directory.join("notes.md"), "My notes").unwrap(),
                "directory" => fs::create_dir(directory.join("empty")).unwrap(),
                "executable" => fs::set_permissions(
                    directory.join("SKILL.md"),
                    fs::Permissions::from_mode(0o755),
                )
                .unwrap(),
                "symlink" => symlink("SKILL.md", directory.join("alias")).unwrap(),
                _ => unreachable!(),
            }
            for dry_run in [true, false] {
                assert!(install(&paths, dry_run).is_err(), "{change}");
                assert!(!paths.root.join(".assistant-installing").exists());
            }
            assert!(directory.exists());
        }
    }

    #[test]
    fn refuses_unmanaged_and_redirected_slots_and_local_source_paths() {
        for slot in ["directory", "symlink", "broken", "parent"] {
            let (temporary, paths) = store();
            let outside = temporary.path().join("outside");
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("SKILL.md"), "Keep this").unwrap();
            let destination = paths.local_skills_dir.join("dalo");
            match slot {
                "directory" => fs::create_dir(&destination).unwrap(),
                "symlink" => symlink(&outside, &destination).unwrap(),
                "broken" => symlink(outside.join("missing"), &destination).unwrap(),
                "parent" => {
                    fs::remove_dir(&paths.local_skills_dir).unwrap();
                    symlink(&outside, &paths.local_skills_dir).unwrap();
                }
                _ => unreachable!(),
            }
            assert!(install(&paths, false).is_err(), "{slot}");
            assert_eq!(
                fs::read_to_string(outside.join("SKILL.md")).unwrap(),
                "Keep this"
            );
        }
    }

    #[test]
    fn preserves_unknown_receipts_and_interrupted_installations() {
        let (_temporary, paths) = store();
        let directory = install(&paths, false).unwrap().skill_path;
        let receipt = directory.join(RECEIPT);
        let original = fs::read_to_string(&receipt).unwrap();
        let future = original.replace("schema_version = 1", "schema_version = 99");
        fs::write(&receipt, &future).unwrap();
        assert!(install(&paths, false).is_err());
        assert_eq!(fs::read_to_string(&receipt).unwrap(), future);
        fs::write(&receipt, original).unwrap();
        let recovery = paths.root.join(".assistant-installing");
        fs::create_dir(&recovery).unwrap();
        fs::rename(&directory, recovery.join("previous")).unwrap();
        assert!(install(&paths, false).is_err());
        assert!(recovery.join("previous/SKILL.md").exists());
        assert!(!directory.exists());
    }

    #[test]
    fn mcp_bundle_lists_every_skill_file_and_installs_beside_the_assistant() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("skills")
            .join(MCP_SLOT);
        let mut on_disk = BTreeMap::new();
        snapshot(&root, &root, &mut on_disk).unwrap();
        let listed = bundle_receipt("0", MCP_FILES).entries;
        assert_eq!(
            on_disk.keys().collect::<Vec<_>>(),
            listed.keys().collect::<Vec<_>>()
        );
        let (_temporary, paths) = store();
        install(&paths, false).unwrap();
        let report = install_mcp(&paths, false).unwrap();
        assert_eq!(report.action, AssistantInstallAction::Install);
        assert_eq!(report.skill_path, paths.local_skills_dir.join(MCP_SLOT));
        assert!(!paths.root.join(".assistant-installing-dalo-mcp").exists());
        fs::write(report.skill_path.join("SKILL.md"), "My changes").unwrap();
        assert!(uninstall_mcp(&paths, false).is_err());
        assert!(report.skill_path.join("SKILL.md").exists());
    }

    #[test]
    fn publishing_never_replaces_even_an_empty_concurrent_directory() {
        let temporary = tempfile::tempdir().unwrap();
        let staged = temporary.path().join("staged");
        let occupied = temporary.path().join("occupied");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("payload"), "New").unwrap();
        fs::create_dir(&occupied).unwrap();
        assert!(publish(&staged, &occupied).is_err());
        assert!(staged.join("payload").exists());
        assert_eq!(fs::read_dir(&occupied).unwrap().count(), 0);
    }

    #[test]
    fn failed_replacement_restores_the_complete_previous_bundle() {
        let (_temporary, paths) = store();
        let old = [
            ("SKILL.md", "# Original"),
            ("references/old.md", "Keep this"),
        ];
        let installed = install_bundle(&paths, "dalo", false, "0.1.0", &old).unwrap();
        let receipt = fs::read(installed.skill_path.join(RECEIPT)).unwrap();
        let failure = install_bundle_using(&paths, "dalo", false, "0.2.0", FILES, |from, to| {
            if from.file_name().unwrap() == "new" {
                Err(std::io::Error::other("injected publication failure").into())
            } else {
                publish(from, to)
            }
        });
        assert!(
            failure
                .unwrap_err()
                .to_string()
                .contains("injected publication failure")
        );
        assert_eq!(
            fs::read(installed.skill_path.join(RECEIPT)).unwrap(),
            receipt
        );
        assert_eq!(
            fs::read_to_string(installed.skill_path.join("references/old.md")).unwrap(),
            "Keep this"
        );
        assert!(!paths.root.join(".assistant-installing").exists());
        assert_eq!(
            install_bundle(&paths, "dalo", false, "0.1.0", &old)
                .unwrap()
                .action,
            AssistantInstallAction::Existing
        );
    }

    #[test]
    fn concurrent_occupation_preserves_both_recovery_and_foreign_content() {
        let (_temporary, paths) = store();
        let old = [("SKILL.md", "# Original")];
        let installed = install_bundle(&paths, "dalo", false, "0.1.0", &old).unwrap();
        let failure = install_bundle_using(&paths, "dalo", false, "0.2.0", FILES, |from, to| {
            if from.file_name().unwrap() == "new" {
                fs::create_dir(to)?;
                fs::write(to.join("SKILL.md"), "# Concurrent custom skill")?;
            }
            publish(from, to)
        });
        assert!(
            failure
                .unwrap_err()
                .to_string()
                .contains("the previous bundle remains at")
        );
        assert_eq!(
            fs::read_to_string(installed.skill_path.join("SKILL.md")).unwrap(),
            "# Concurrent custom skill"
        );
        let transaction = paths.root.join(".assistant-installing");
        assert_eq!(
            fs::read_to_string(transaction.join("previous/SKILL.md")).unwrap(),
            "# Original"
        );
        assert!(transaction.join("new/SKILL.md").is_file());
        assert!(
            install(&paths, false)
                .unwrap_err()
                .to_string()
                .contains("interrupted assistant installation")
        );
    }

    /// Leaves what a removal of the installed `dalo-mcp` skill leaves when
    /// it is killed while deleting the moved slot.
    fn interrupt_mcp_removal(paths: &StorePaths) -> PathBuf {
        let removal = removal_directory(paths, MCP_SLOT);
        fs::rename(paths.local_skills_dir.join(MCP_SLOT), &removal).unwrap();
        fs::remove_file(removal.join("SKILL.md")).unwrap();
        removal
    }

    #[test]
    fn the_next_mcp_install_or_uninstall_finishes_an_interrupted_removal() {
        let (_temporary, paths) = store();
        let skill = paths.local_skills_dir.join(MCP_SLOT);
        install_mcp(&paths, false).unwrap();
        let removal = interrupt_mcp_removal(&paths);
        // Dry runs report the leftover and leave it.
        assert_eq!(
            install_mcp(&paths, true).unwrap().action,
            AssistantInstallAction::Install
        );
        assert_eq!(uninstall_mcp(&paths, true).unwrap(), None);
        assert_eq!(mcp_pending_removal(&paths).unwrap(), Some(removal.clone()));
        assert!(removal.join(RECEIPT).is_file());
        let installed = install_mcp(&paths, false).unwrap();
        assert_eq!(installed.action, AssistantInstallAction::Install);
        assert!(!removal.exists());
        assert!(skill.join("SKILL.md").is_file());

        interrupt_mcp_removal(&paths);
        assert_eq!(uninstall_mcp(&paths, false).unwrap(), None);
        assert!(!removal.exists());
        assert_eq!(mcp_pending_removal(&paths).unwrap(), None);

        // A leftover beside an installed slot goes first, then the slot.
        install_mcp(&paths, false).unwrap();
        interrupt_mcp_removal(&paths);
        let version = env!("CARGO_PKG_VERSION");
        install_bundle_using(&paths, MCP_SLOT, false, version, MCP_FILES, publish).unwrap();
        assert_eq!(
            uninstall_mcp(&paths, false).unwrap().as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert!(!removal.exists());
        assert!(!skill.exists());
    }

    #[test]
    fn an_interrupted_mcp_installation_still_refuses() {
        let (_temporary, paths) = store();
        let transaction = paths.root.join(".assistant-installing-dalo-mcp");
        fs::create_dir_all(transaction.join("new")).unwrap();
        for dry_run in [true, false] {
            assert!(
                install_mcp(&paths, dry_run)
                    .unwrap_err()
                    .to_string()
                    .contains("interrupted dalo-mcp skill installation")
            );
        }
        assert!(transaction.join("new").is_dir());
        assert!(!paths.local_skills_dir.join(MCP_SLOT).exists());
    }

    #[test]
    fn a_removal_leftover_that_is_not_a_directory_is_blocked_and_kept() {
        for kind in ["symlink", "file"] {
            let (temporary, paths) = store();
            install_mcp(&paths, false).unwrap();
            let outside = temporary.path().join("outside");
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("SKILL.md"), "Keep this").unwrap();
            let removal = removal_directory(&paths, MCP_SLOT);
            match kind {
                "symlink" => symlink(&outside, &removal).unwrap(),
                "file" => fs::write(&removal, "Keep this").unwrap(),
                _ => unreachable!(),
            }
            for dry_run in [true, false] {
                assert!(install_mcp(&paths, dry_run).is_err(), "{kind}");
                assert!(uninstall_mcp(&paths, dry_run).is_err(), "{kind}");
            }
            assert!(mcp_pending_removal(&paths).is_err(), "{kind}");
            let metadata = fs::symlink_metadata(&removal).unwrap();
            assert_eq!(metadata.is_symlink(), kind == "symlink");
            assert_eq!(
                fs::read_to_string(outside.join("SKILL.md")).unwrap(),
                "Keep this"
            );
            assert!(
                paths
                    .local_skills_dir
                    .join(MCP_SLOT)
                    .join(RECEIPT)
                    .is_file()
            );
        }
    }

    #[test]
    fn an_edited_or_unverifiable_removal_leftover_is_kept_and_blocks() {
        for change in ["edited", "added", "no-receipt"] {
            let (_temporary, paths) = store();
            install_mcp(&paths, false).unwrap();
            let removal = interrupt_mcp_removal(&paths);
            let kept = match change {
                "edited" => {
                    fs::write(removal.join("references/setup.md"), "My edit").unwrap();
                    removal.join("references/setup.md")
                }
                "added" => {
                    fs::write(removal.join("notes.md"), "My edit").unwrap();
                    removal.join("notes.md")
                }
                "no-receipt" => {
                    fs::remove_file(removal.join(RECEIPT)).unwrap();
                    fs::write(removal.join("references/setup.md"), "My edit").unwrap();
                    removal.join("references/setup.md")
                }
                _ => unreachable!(),
            };
            for dry_run in [true, false] {
                for result in [
                    install_mcp(&paths, dry_run).map(|_| ()),
                    uninstall_mcp(&paths, dry_run).map(|_| ()),
                ] {
                    let message = result.unwrap_err().to_string();
                    assert!(
                        message.contains(&format!("`{}`", removal.display())),
                        "{change}: {message}"
                    );
                    assert!(
                        message.contains("no longer matches its receipt"),
                        "{change}: {message}"
                    );
                }
            }
            assert_eq!(fs::read_to_string(&kept).unwrap(), "My edit", "{change}");
            assert_eq!(removal.join(RECEIPT).is_file(), change != "no-receipt");
            assert!(!paths.local_skills_dir.join(MCP_SLOT).exists());
        }
    }

    #[test]
    fn an_empty_removal_leftover_is_finished() {
        let (_temporary, paths) = store();
        let removal = removal_directory(&paths, MCP_SLOT);
        fs::create_dir(&removal).unwrap();
        assert_eq!(
            install_mcp(&paths, false).unwrap().action,
            AssistantInstallAction::Install
        );
        assert!(!removal.exists());
    }

    #[test]
    fn an_mcp_slot_edited_just_before_its_removal_is_moved_back_and_kept() {
        let (_temporary, paths) = store();
        let skill = install_mcp(&paths, false).unwrap().skill_path;
        let failure = uninstall_bundle_using(&paths, MCP_SLOT, false, |from, to| {
            fs::write(from.join("SKILL.md"), "Edited just now")?;
            publish(from, to)
        });
        assert!(
            failure
                .unwrap_err()
                .to_string()
                .contains("changed during its removal")
        );
        assert_eq!(
            fs::read_to_string(skill.join("SKILL.md")).unwrap(),
            "Edited just now"
        );
        assert!(skill.join(RECEIPT).is_file());
        assert!(!removal_directory(&paths, MCP_SLOT).exists());
    }

    #[test]
    fn mcp_uninstall_refuses_a_slot_without_receipt_or_behind_a_symlink() {
        for slot in ["unrecorded", "symlink"] {
            let (temporary, paths) = store();
            let outside = temporary.path().join("outside");
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("SKILL.md"), "Keep this").unwrap();
            let skill = paths.local_skills_dir.join(MCP_SLOT);
            match slot {
                "unrecorded" => {
                    fs::create_dir(&skill).unwrap();
                    fs::write(skill.join("SKILL.md"), "Keep this").unwrap();
                }
                "symlink" => symlink(&outside, &skill).unwrap(),
                _ => unreachable!(),
            }
            for dry_run in [true, false] {
                assert!(uninstall_mcp(&paths, dry_run).is_err(), "{slot}");
            }
            assert_eq!(
                fs::read_to_string(skill.join("SKILL.md")).unwrap(),
                "Keep this"
            );
            assert_eq!(
                fs::symlink_metadata(&skill).unwrap().is_symlink(),
                slot == "symlink"
            );
            assert!(!removal_directory(&paths, MCP_SLOT).exists());
        }
    }

    /// Installs an unmodified `dalo-mcp` skill of an earlier release.
    fn install_stale_mcp(paths: &StorePaths) -> PathBuf {
        let old = [("SKILL.md", "# Original")];
        install_bundle_using(paths, MCP_SLOT, false, "0.1.0", &old, publish)
            .unwrap()
            .skill_path
    }

    fn failing_publication(from: &Path, to: &Path) -> DaloResult<()> {
        if from.file_name().unwrap() == "new" {
            Err(std::io::Error::other("injected publication failure").into())
        } else {
            publish(from, to)
        }
    }

    #[test]
    fn only_a_failed_mcp_update_warns() {
        let (_temporary, paths) = store();
        assert_eq!(refresh_mcp(&paths), None);
        assert!(!paths.local_skills_dir.join(MCP_SLOT).exists());
        let skill = install_stale_mcp(&paths);
        let warning = refresh_mcp_using(&paths, failing_publication).unwrap();
        assert!(
            warning.contains("dalo-mcp skill could not be updated"),
            "{warning}"
        );
        assert!(
            warning.contains("injected publication failure"),
            "{warning}"
        );
        assert_eq!(
            fs::read_to_string(skill.join("SKILL.md")).unwrap(),
            "# Original"
        );
        // A modified skill stays silent here; `dalo mcp assistant status`
        // reports it.
        fs::write(skill.join("SKILL.md"), "My changes").unwrap();
        assert_eq!(refresh_mcp_using(&paths, failing_publication), None);
        fs::write(skill.join("SKILL.md"), "# Original").unwrap();
        assert_eq!(refresh_mcp(&paths), None);
        assert_eq!(
            read_existing(&skill, MCP_SLOT)
                .unwrap()
                .unwrap()
                .dalo_version,
            env!("CARGO_PKG_VERSION")
        );
    }

    #[test]
    fn automatic_preparation_carries_a_failed_mcp_update_as_its_warning() {
        let (_temporary, paths) = store();
        install_stale_mcp(&paths);
        let report = prepare_automatic_with(&paths, |paths| {
            refresh_mcp_using(paths, failing_publication)
        });
        assert!(
            report
                .warning
                .as_deref()
                .is_some_and(|warning| warning.contains("injected publication failure")),
            "{report:?}"
        );
        assert!(serde_json::to_value(&report).unwrap()["warning"].is_string());
        let quiet = serde_json::to_value(status(&paths)).unwrap();
        assert!(quiet.get("warning").is_none(), "{quiet}");
    }

    #[test]
    fn blocked_mcp_messages_name_the_dalo_mcp_slot() {
        let (_temporary, paths) = store();
        let skill = paths.local_skills_dir.join(MCP_SLOT);
        fs::create_dir(&skill).unwrap();
        for message in [
            install_mcp(&paths, false).unwrap_err().to_string(),
            uninstall_mcp(&paths, true).unwrap_err().to_string(),
        ] {
            assert!(
                message.contains("is not a recorded bundled dalo-mcp skill"),
                "{message}"
            );
            assert!(
                message.contains("resolve the local dalo-mcp slot"),
                "{message}"
            );
            assert!(!message.contains("local dalo slot"), "{message}");
        }
        fs::remove_dir(&skill).unwrap();
        install_mcp(&paths, false).unwrap();
        fs::write(skill.join("SKILL.md"), "My changes").unwrap();
        let message = install_mcp(&paths, false).unwrap_err().to_string();
        assert!(
            message.contains("the bundled dalo-mcp skill at"),
            "{message}"
        );
        // The assistant's own slot keeps its wording.
        fs::create_dir(paths.local_skills_dir.join("dalo")).unwrap();
        let message = install(&paths, false).unwrap_err().to_string();
        assert!(
            message.contains(
                "not a recorded bundled assistant; preserve it and resolve the local dalo slot"
            ),
            "{message}"
        );
    }

    #[test]
    fn a_missing_lock_in_an_initialized_store_does_not_block_the_assistant() {
        let (_temporary, paths) = store();
        fs::remove_file(&paths.lock_file).unwrap();

        // `sync` prepares the assistant before it rewrites the lock, so the
        // companion step must not report the store as uninitialized.
        let mut report = status(&paths);
        deliver_companion_links_locked(&paths, false, AssistantState::Current, &mut report)
            .expect("a store with config.toml is initialized");

        fs::remove_file(&paths.config_file).unwrap();
        assert!(matches!(
            deliver_companion_links_locked(&paths, false, AssistantState::Current, &mut report),
            Err(DaloError::StoreNotInitialized { .. })
        ));
    }

    #[test]
    fn on_use_should_skip_lock_contention_without_blocking_or_error() {
        let (_temporary, paths) = store();
        let before = AssistantStatusReport {
            store: paths.root.clone(),
            skill_path: paths.local_skills_dir.join("dalo"),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            installed_version: None,
            state: AssistantState::Missing,
            reason: None,
            external_paths: Vec::new(),
            undelivered_targets: Vec::new(),
            delivered_paths: Vec::new(),
            next_command: None,
            warning: None,
        };
        let _held_lock = store::StoreLock::acquire(&paths).unwrap();
        let start = std::time::Instant::now();
        let after = on_use_from(&paths, false, &before).unwrap();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "on_use should not wait out the 4s store-lock retry ladder"
        );
        assert_eq!(after, before);
        assert!(!paths.root.join(NOTICE_MARKER).exists());
    }
}
