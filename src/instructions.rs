//! Instruction packs rendered into managed blocks of agent instruction files.
//!
//! A managed block is delimited by paired markers
//! `<!-- dalo:start <pack-id> -->` and `<!-- dalo:end <pack-id> -->`. Only the
//! bytes between a pack's markers are ever rewritten; everything outside any
//! managed block is preserved.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Component;
use std::path::{Path, PathBuf};

use rustix::fs::{
    self as fs_at, CWD, Dir, Gid, Mode, OFlags, RenameFlags, Uid, fchown, renameat_with,
};
use rustix::io::Errno;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::error::{DaloError, DaloResult};
use crate::git;
use crate::lockfile::LockedInstructionPack;
use crate::source::{SourceConfig, SourceKind};
use crate::store::{self, ApprovalRecord, StorePaths};

const START_MARKER_PREFIX: &str = "<!-- dalo:start ";
const END_MARKER_PREFIX: &str = "<!-- dalo:end ";
const MAX_INSTRUCTION_PACK_BYTES: u64 = 256 * 1024;

/// A versioned instruction pack: standing agent-facing conventions as Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionPack {
    /// Pack ID.
    pub id: String,
    /// Declared version, when present in frontmatter.
    pub version: Option<String>,
    /// Rendered Markdown body.
    pub body: String,
}

/// Report from enabling or disabling an instruction pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionPackReport {
    /// Pack ID.
    pub pack_id: String,
    /// Source that owns the pack.
    pub source_id: String,
    /// Instruction-file target affected.
    pub target: PathBuf,
    /// What happened: `enabled`, `disabled`, or `unchanged`.
    pub action: String,
    /// Whether the command ran as dry-run.
    pub dry_run: bool,
    /// Non-fatal recovery detail, such as a malformed block left untouched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Preview or result of keeping an edited source-backed block as a local pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionAdoptReport {
    /// Source-qualified pack being replaced in this target.
    pub source_ref: String,
    /// Local pack ID.
    pub pack_id: String,
    /// Physical instruction target affected.
    pub target: PathBuf,
    /// New pack in the local Git source, left uncommitted for review.
    pub local_path: PathBuf,
    /// Exact source commit from which the active block originated.
    pub source_commit: String,
    /// Adopted Markdown body, without markers or generated metadata.
    pub body: String,
    /// Whether this is a preview without filesystem mutations.
    pub dry_run: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Report from enabling or disabling one pack across logical agent targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionPackBatchReport {
    /// Pack ID.
    pub pack_id: String,
    /// Source that owns the pack.
    pub source_id: String,
    /// De-duplicated physical destination operations.
    pub operations: Vec<InstructionTargetOperationReport>,
    /// Linked targets skipped cleanly because they have no verified single native global instruction file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_targets: Vec<crate::target::SkippedInstructionTarget>,
    /// Whether this operation updated the declarative global instruction set across all linked targets.
    #[serde(default, skip_serializing_if = "is_false")]
    pub global: bool,
    /// Whether the command ran as dry-run.
    pub dry_run: bool,
}

/// One de-duplicated instruction-file operation in a batch report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionTargetOperationReport {
    /// Logical target IDs mapped to this physical destination.
    pub logical_targets: Vec<String>,
    /// Effective physical instruction-file path.
    pub target: PathBuf,
    /// What happened: `enabled`, `disabled`, or `unchanged`.
    pub action: String,
    /// Non-fatal recovery detail, such as a malformed block left untouched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// One source-backed instruction update performed as part of `dalo sync`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionSyncOperation {
    /// Source that owns the already-active pack.
    pub source_id: String,
    /// Pack ID.
    pub pack_id: String,
    /// Effective physical instruction-file path.
    pub target: PathBuf,
    /// What happened: `refreshed` or `unchanged`.
    pub action: String,
    /// Previously rendered immutable source commit.
    pub previous_commit: String,
    /// Newly rendered immutable source commit.
    pub commit: String,
}

/// Result of reconciling already-active source-backed packs during sync.
#[derive(Debug)]
pub struct InstructionSyncResult {
    /// Updated lock entries, preserving local packs unchanged.
    pub active_instruction_packs: Vec<LockedInstructionPack>,
    /// Source revisions considered by this sync.
    pub operations: Vec<InstructionSyncOperation>,
    /// Packs deactivated because their manifest-derived source was removed.
    pub removal_operations: Vec<InstructionRemovalOperation>,
    /// Linked targets skipped cleanly because they lack a verified single native global instruction file.
    pub skipped_targets: Vec<crate::target::SkippedInstructionTarget>,
    /// Target snapshots retained until the companion user lock is committed.
    pub rollback: Option<InstructionRefreshRollback>,
}

/// One active instruction pack removed with its owning source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionRemovalOperation {
    /// Source that owned the pack.
    pub source_id: String,
    /// Pack ID.
    pub pack_id: String,
    /// Effective physical instruction-file path.
    pub target: PathBuf,
    /// What happened: `removed`, `lock_removed`, or `left_in_place` (every
    /// target of the block left `config.toml`; sync kept the block and its
    /// lock entry and no longer refreshes it).
    pub action: String,
    /// Recovery detail when the managed block could not be removed safely.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Result of removing active packs whose owning sources are being removed.
#[derive(Debug)]
pub struct InstructionSourceRemovalResult {
    /// Lock entries that remain active after removal.
    pub active_instruction_packs: Vec<LockedInstructionPack>,
    /// Pack removals for human and JSON reporting.
    pub operations: Vec<InstructionRemovalOperation>,
    /// Target snapshots retained until source-removal metadata commits.
    pub rollback: Option<InstructionRefreshRollback>,
}

/// In-memory rollback for instruction target writes awaiting lock commit.
#[derive(Debug)]
pub struct InstructionRefreshRollback {
    prepared: Vec<PreparedInstructionMutation>,
    written: Vec<(usize, TargetIdentity)>,
    _target_locks: Vec<TargetLock>,
}

impl InstructionRefreshRollback {
    /// Restore every instruction target written by the pending sync.
    pub fn restore(self) -> DaloResult<()> {
        let mut failures = Vec::new();
        for (index, identity) in self.written.iter().rev() {
            let mutation = &self.prepared[*index];
            let snapshot = TargetSnapshot {
                target: mutation.snapshot.target.clone(),
                content: mutation.snapshot.content.clone(),
                identity: mutation.snapshot.identity,
            };
            if let Err(error) = restore_target(
                snapshot,
                mutation
                    .rendered
                    .as_deref()
                    .expect("only rendered mutations are recorded as written"),
                *identity,
            ) {
                failures.push(error.to_string());
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(DaloError::Io(std::io::Error::other(failures.join("; "))))
        }
    }
}

/// Read-only preview of a global instruction pack for `dalo plugin review`.
#[derive(Debug, Clone)]
pub(crate) struct GlobalInstructionReviewPreview {
    /// Pack Markdown body.
    pub body: String,
    /// Normalized SHA-256 hex digest of the pack body.
    pub content_hash: String,
    /// Deterministic display labels for native global instruction file destinations.
    pub display_destinations: Vec<String>,
    /// Linked targets without a verified global instruction file.
    pub skipped_targets: Vec<crate::target::SkippedInstructionTarget>,
    /// Explicit file-scoped bindings recorded in `lock.toml` (for example `./AGENTS.md`).
    pub file_scoped_targets: Vec<PathBuf>,
}

/// Normalize a user pack selector (`<pack>` or `<source>:<pack>`) to its
/// canonical `<source>:<pack>` reference without mutating or touching disk.
pub fn canonical_pack_ref(selector: &str) -> DaloResult<String> {
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    Ok(format!("{source_id}:{pack_id}"))
}

/// Canonical `<source>:<pack>` references for instruction packs declared
/// globally in `config.instructions.global`.
///
/// File-scoped lock entries (such as `./AGENTS.md` or `--target codex`) are
/// intentionally excluded so a single-file binding never falsely satisfies
/// global activation in planning or `plugin review`.
#[must_use]
pub fn globally_enabled_pack_refs(config: &crate::config::UserConfig) -> BTreeSet<String> {
    config
        .instructions
        .global
        .iter()
        .map(|entry| {
            if entry.contains(':') {
                entry.clone()
            } else {
                format!("local:{entry}")
            }
        })
        .collect()
}

/// Inspect an instruction pack and its global delivery destinations without
/// acquiring target locks, requiring source approval yet, or mutating disk.
pub(crate) fn preview_pack_for_global_review(
    paths: &StorePaths,
    selector: &str,
) -> DaloResult<GlobalInstructionReviewPreview> {
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    let pack = if source_id == "local" {
        read_local_pack(paths, &pack_id)?
    } else {
        let config = store::read_config(paths)?;
        let source = config
            .sources
            .iter()
            .find(|source| source.id == source_id)
            .ok_or_else(|| {
                DaloError::unknown_source(
                    source_id.clone(),
                    config
                        .sources
                        .iter()
                        .map(|source| source.id.clone())
                        .collect(),
                )
            })?;
        if !source.enabled {
            return Err(DaloError::StateError {
                reason: format!(
                    "instruction pack source `{source_id}` is disabled; enable the source before activating `{selector}`"
                ),
            });
        }
        read_source_pack(source, &pack_id)?
    };
    let content_hash = block_sha256(&pack.body);
    let state = store::read_state(paths)?;
    let linked = crate::target::resolve_linked_instruction_files(&state.targets)?;
    let lock = store::read_user_lock(paths).unwrap_or_else(|_| crate::lockfile::UserLock::empty());
    let file_scoped_targets = lock
        .active_instruction_packs
        .iter()
        .filter(|entry| {
            entry.source_id == source_id
                && entry.pack_id == pack_id
                && !crate::target::is_known_native_instruction_file(&lock_entry_target_path(
                    paths,
                    &entry.target,
                ))
        })
        .map(|entry| entry.target.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut display_destinations = linked
        .destinations
        .iter()
        .map(|dest| {
            let display_path = deterministic_instruction_destination_display(dest, &state.targets);
            format!("{display_path} [{}]", dest.logical_targets.join(", "))
        })
        .collect::<Vec<_>>();
    display_destinations.sort();
    Ok(GlobalInstructionReviewPreview {
        body: pack.body,
        content_hash,
        display_destinations,
        skipped_targets: linked.skipped_targets,
        file_scoped_targets,
    })
}

fn deterministic_instruction_destination_display(
    dest: &crate::target::InstructionFileDestination,
    targets: &[crate::store::TargetState],
) -> String {
    if dest.logical_targets.len() == 1
        && let Some(target_id) = dest.logical_targets.first()
        && let Some(target) = targets.iter().find(|candidate| candidate.id == *target_id)
        && target.configured_hook_root().is_none()
    {
        match target.provider_id() {
            "codex" => return "~/.codex/AGENTS.md".to_owned(),
            "claude" => return "~/.claude/CLAUDE.md".to_owned(),
            "antigravity" => return "~/.gemini/AGENTS.md".to_owned(),
            "opencode" => return "~/.config/opencode/AGENTS.md".to_owned(),
            _ => {}
        }
    }
    crate::status::compact_human_path(&dest.path)
}

/// Enable one pack across de-duplicated logical target destinations.
pub fn enable_pack_for_targets(
    paths: &StorePaths,
    selector: &str,
    destinations: &[crate::target::InstructionFileDestination],
    dry_run: bool,
) -> DaloResult<InstructionPackBatchReport> {
    if destinations.is_empty() {
        return Err(DaloError::InvalidArgument {
            reason: "at least one instruction target is required".to_owned(),
        });
    }
    let resolved = resolve_pack(paths, selector)?;
    let marker_id = marker_id(&resolved.source_id, &resolved.pack.id);
    let destinations = physical_destinations(destinations)?;
    let mut lock = store::read_user_lock(paths)?;
    let mut prepared = Vec::with_capacity(destinations.len());
    let mut target_locks = Vec::with_capacity(destinations.len());
    for destination in &destinations {
        let target = normalize_target_path(&destination.path)?;
        if !dry_run {
            target_locks.push(acquire_target_lock(paths, &target)?);
        }
        let snapshot = target_snapshot(&target)?;
        let existing = snapshot.content.clone().unwrap_or_default();
        let rendered = render_pack_block_for_enable(
            paths,
            false,
            &lock,
            &resolved.source_id,
            &resolved.pack.id,
            &target,
            &existing,
            &marker_id,
            &resolved.pack.body,
        )?;
        prepared.push(PreparedInstructionMutation {
            logical_targets: destination.logical_targets.clone(),
            target,
            snapshot,
            rendered: Some(rendered),
            action: "enabled".to_owned(),
            warning: None,
        });
    }
    let rendered_block_hash = Some(block_sha256(&render_pack_managed_block_with_line_ending(
        &marker_id,
        &resolved.pack.body,
        "\n",
    )?));
    // An explicit file binding the destination reaches, for example a
    // project file the target's file already links to, stays its own entry
    // next to the target's delivery, or a later global disable or unlink
    // would retire it with the target's. It now holds this render.
    let configured = store::read_state(paths)
        .map(|state| state.targets)
        .unwrap_or_default();
    let file_binding = |entry: &LockedInstructionPack| {
        is_explicit_file_binding(paths, entry, &[])
            && is_explicit_file_binding(paths, entry, &configured)
    };
    for mutation in &prepared {
        let reaches = |entry: &LockedInstructionPack| {
            entry.source_id == resolved.source_id
                && entry.pack_id == resolved.pack.id
                && targets_match(paths, entry, &mutation.target)
        };
        for entry in &mut lock.active_instruction_packs {
            if reaches(entry) && file_binding(entry) {
                entry.commit.clone_from(&resolved.commit);
                entry.version.clone_from(&resolved.pack.version);
                entry.rendered_block_hash.clone_from(&rendered_block_hash);
            }
        }
        lock.active_instruction_packs
            .retain(|entry| !(reaches(entry) && !file_binding(entry)));
        lock.active_instruction_packs.push(LockedInstructionPack {
            pack_id: resolved.pack.id.clone(),
            target: mutation.target.clone(),
            logical_targets: mutation.logical_targets.clone(),
            source_id: resolved.source_id.clone(),
            commit: resolved.commit.clone(),
            version: resolved.pack.version.clone(),
            rendered_block_hash: rendered_block_hash.clone(),
        });
    }
    sort_instruction_lock_entries(&mut lock.active_instruction_packs);
    if !dry_run {
        apply_prepared_instruction_mutations(paths, prepared.as_mut_slice(), &lock)?;
    }
    let operations = prepared
        .into_iter()
        .map(PreparedInstructionMutation::into_report)
        .collect();
    drop(target_locks);
    Ok(InstructionPackBatchReport {
        pack_id: resolved.pack.id,
        source_id: resolved.source_id,
        operations,
        skipped_targets: Vec::new(),
        global: false,
        dry_run,
    })
}

/// Enable one instruction pack globally across all currently linked targets
/// with verified native global instruction files, and persist that global
/// intent declaratively in `config.toml` so future `dalo target link` + `dalo sync`
/// runs deliver it automatically.
pub fn enable_pack_globally(
    paths: &StorePaths,
    selector: &str,
    dry_run: bool,
) -> DaloResult<InstructionPackBatchReport> {
    let resolved = resolve_pack(paths, selector)?;
    let canonical = format!("{}:{}", resolved.source_id, resolved.pack.id);
    let state = store::read_state(paths)?;
    let linked = crate::target::resolve_linked_instruction_files(&state.targets)?;

    let config_undo = if dry_run {
        None
    } else {
        let mut config = store::read_config(paths)?;
        if config.instructions.global.contains(&canonical) {
            None
        } else {
            config.instructions.global.push(canonical);
            config.instructions.global.sort();
            config.instructions.global.dedup();
            Some(store::write_config_with_undo(paths, &config)?)
        }
    };
    let batch = if linked.destinations.is_empty() {
        Ok(InstructionPackBatchReport {
            pack_id: resolved.pack.id,
            source_id: resolved.source_id,
            operations: Vec::new(),
            skipped_targets: Vec::new(),
            global: true,
            dry_run,
        })
    } else {
        enable_pack_for_targets(paths, selector, &linked.destinations, dry_run)
    };
    let mut report = undo_config_on_error(batch, config_undo)?;
    report.skipped_targets = linked.skipped_targets;
    report.global = true;
    Ok(report)
}

/// Undoes the `config.toml` write of a global enable or disable when the
/// instruction files or `lock.toml` could not be updated after it.
///
/// `config.toml` is written first, so a config that cannot be written
/// stops the command before any instruction file changes; the file and
/// lock writes after it roll themselves back on failure.
fn undo_config_on_error<T>(
    result: DaloResult<T>,
    config_undo: Option<store::StoreFileUndo>,
) -> DaloResult<T> {
    let Err(error) = result else {
        return result;
    };
    match config_undo.map(store::StoreFileUndo::restore) {
        Some(Err(restore_error)) => Err(DaloError::StateError {
            reason: format!("{error}; config.toml could not be restored: {restore_error}"),
        }),
        _ => Err(error),
    }
}

/// Disable one instruction pack globally across all linked targets, any
/// known native global instruction files, and the orphaned blocks of
/// targets removed from `config.toml`, removing it from `config.toml` while
/// leaving explicit project-file bindings (such as `./AGENTS.md`) intact.
pub fn disable_pack_globally(
    paths: &StorePaths,
    selector: &str,
    dry_run: bool,
) -> DaloResult<InstructionPackBatchReport> {
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    let canonical = format!("{source_id}:{pack_id}");
    let state = store::read_state(paths)?;
    let linked = crate::target::resolve_linked_instruction_files(&state.targets)?;
    let lock = store::read_user_lock(paths)?;

    let mut by_path = BTreeMap::<PathBuf, Vec<String>>::new();
    for dest in &linked.destinations {
        by_path
            .entry(dest.path.clone())
            .or_default()
            .extend(dest.logical_targets.iter().cloned());
    }
    // A deleted case-only alias of a target's file, such as
    // `~/.claude/claude.md` on a case-insensitive file system, still names
    // that file; while it exists, `is_known_native_instruction_file`
    // already finds it by the file it resolves to.
    let deleted_native_alias = |path: &Path| {
        fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            && crate::target::names_native_instruction_file(path, &state.targets)
    };
    for entry in &lock.active_instruction_packs {
        let entry_path = lock_entry_target_path(paths, &entry.target);
        if entry.source_id == source_id
            && entry.pack_id == pack_id
            && (crate::target::is_known_native_instruction_file(&entry_path)
                || deleted_native_alias(&entry_path))
        {
            let target_path = lock_entry_target_path(paths, &entry.target);
            by_path
                .entry(target_path)
                .or_default()
                .extend(entry.logical_targets.iter().cloned());
        }
    }
    // Blocks of this pack whose targets all left config.toml, such as a
    // removed named target's file. Once the pack is no longer global they
    // would stop being orphans and sync would refresh them again, so they
    // are disabled here too. Their entries are retired even when an explicit
    // file binding of the pack reaches the same file, for example through a
    // link: `disable_pack_for_targets` then keeps the block for that binding.
    for index in orphaned_entry_indexes(
        paths,
        &lock.active_instruction_packs,
        std::slice::from_ref(&canonical),
        &state.targets,
        &linked.destinations,
    ) {
        let entry = &lock.active_instruction_packs[index];
        if entry.source_id != source_id || entry.pack_id != pack_id {
            continue;
        }
        let target_path = lock_entry_target_path(paths, &entry.target);
        by_path
            .entry(target_path)
            .or_default()
            .extend(entry.logical_targets.iter().cloned());
    }
    // Deliveries recorded for a file that no configured target uses any
    // more, enabled or not. A target's file that was a link to another
    // target's file records one entry for both; once the link is gone and
    // one of them left config.toml, that entry is no orphan, because the
    // other target is still configured, yet it names neither target's
    // current file. Kept, sync would go on refreshing it after the pack
    // stopped being global.
    let configured_files = state
        .targets
        .iter()
        .filter_map(|target| {
            crate::target::native_instruction_file_for_target(target)
                .ok()
                .flatten()
        })
        .collect::<Vec<_>>();
    let mut stale = BTreeMap::<PathBuf, Vec<String>>::new();
    for entry in &lock.active_instruction_packs {
        if entry.source_id != source_id
            || entry.pack_id != pack_id
            || entry.logical_targets.is_empty()
            || configured_files
                .iter()
                .any(|file| targets_match(paths, entry, file))
        {
            continue;
        }
        stale
            .entry(lock_entry_target_path(paths, &entry.target))
            .or_default()
            .extend(entry.logical_targets.iter().cloned());
    }
    // Such a file may be gone, may have become something else, such as a
    // folder, or may no longer be writable since the delivery was recorded.
    // When only stale deliveries reach it, it is left untouched and only
    // their entries are retired.
    let reached = by_path
        .keys()
        .map(|path| normalize_target_path(path).map(|path| store::comparable_path(&path)))
        .collect::<DaloResult<BTreeSet<_>>>()?;
    let mut untouched = Vec::new();
    for (path, mut logical_targets) in stale {
        let only_stale = !reached.contains(&store::comparable_path(&normalize_target_path(&path)?));
        if only_stale
            && (read_instruction_file(&path).is_err() || !instruction_file_writable(&path))
        {
            logical_targets.sort();
            logical_targets.dedup();
            untouched.push(crate::target::InstructionFileDestination {
                logical_targets,
                path,
            });
        } else {
            by_path.entry(path).or_default().extend(logical_targets);
        }
    }
    let destinations = by_path
        .into_iter()
        .map(|(path, mut logical_targets)| {
            logical_targets.sort();
            logical_targets.dedup();
            crate::target::InstructionFileDestination {
                logical_targets,
                path,
            }
        })
        .collect::<Vec<_>>();
    // Two of these paths can name one file, for example a target's file
    // linked to another target's; it is handled once.
    let destinations = physical_destinations(&destinations)?;

    let config_undo = if dry_run {
        None
    } else {
        let mut config = store::read_config(paths)?;
        let before = config.instructions.global.len();
        config.instructions.global.retain(|entry| {
            let entry_canonical = if entry.contains(':') {
                entry.clone()
            } else {
                format!("local:{entry}")
            };
            entry_canonical != canonical
        });
        if config.instructions.global.len() == before {
            None
        } else {
            Some(store::write_config_with_undo(paths, &config)?)
        }
    };
    let batch = if destinations.is_empty() && untouched.is_empty() {
        Ok(InstructionPackBatchReport {
            pack_id,
            source_id,
            operations: Vec::new(),
            skipped_targets: Vec::new(),
            global: true,
            dry_run,
        })
    } else {
        disable_pack_for_destinations(
            paths,
            selector,
            &destinations,
            &untouched,
            Some(&state.targets),
            dry_run,
        )
    };
    let mut report = undo_config_on_error(batch, config_undo)?;
    report.skipped_targets = linked.skipped_targets;
    report.global = true;
    Ok(report)
}

/// Whether Dalo can rewrite the instruction file at `path`: a regular file
/// that is not read-only, in a folder that accepts new files.
fn instruction_file_writable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() || metadata.permissions().readonly() {
        return false;
    }
    fs::canonicalize(path)
        .ok()
        .and_then(|file| file.parent().map(Path::to_path_buf))
        .is_some_and(|folder| tempfile::tempfile_in(folder).is_ok())
}

/// Managed-block removals `dalo target unlink` made in one native global
/// instruction file, kept until the unlink commits `state.toml` and
/// `config.toml`.
#[derive(Debug)]
pub(crate) struct GlobalPackRemoval {
    /// Per-pack reports for human and JSON output.
    pub operations: Vec<InstructionTargetOperationReport>,
    /// How to undo the instruction-file and `lock.toml` writes; `None` for a
    /// dry run.
    pub rollback: Option<GlobalPackRemovalRollback>,
}

/// Undoes the instruction-file and `lock.toml` writes of a
/// [`GlobalPackRemoval`] when a later store write of the same command fails.
#[derive(Debug)]
pub(crate) struct GlobalPackRemovalRollback {
    target: InstructionRefreshRollback,
    lock: Option<store::StoreFileUndo>,
}

impl GlobalPackRemovalRollback {
    /// Restores `lock.toml` and the instruction file through the same
    /// verified write paths that changed them; content that changed since
    /// is left as it is and reported.
    pub(crate) fn restore(self) -> DaloResult<()> {
        let mut failures = Vec::new();
        if let Some(lock) = self.lock
            && let Err(error) = lock.restore()
        {
            failures.push(format!("lock.toml could not be restored: {error}"));
        }
        if let Err(error) = self.target.restore() {
            failures.push(error.to_string());
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(DaloError::StateError {
                reason: failures.join("; "),
            })
        }
    }
}

/// Remove Dalo-owned managed blocks for globally enabled instruction packs from
/// one target's native global instruction file during `dalo target unlink`.
///
/// Like a global disable, the decision is made per lock entry, not per file.
/// The unlinked target's deliveries are retired, and so are orphans whose
/// targets all left `config.toml`. An entry that also delivers to another
/// configured target only loses `target_id`. An explicit file binding, such
/// as a project file the target's file links to, is never retired here; the
/// block stays while such a binding or another configured target still
/// reaches the file. `configured_targets` are the targets before the unlink.
///
/// Every pack is removed from one snapshot of the file, which is written
/// once, followed by `lock.toml`; both writes are returned as a rollback the
/// caller restores if its own store writes fail.
pub(crate) fn remove_global_packs_from_target(
    paths: &StorePaths,
    global_packs: &[String],
    target_id: &str,
    native_file: &Path,
    configured_targets: &[crate::store::TargetState],
    dry_run: bool,
) -> DaloResult<GlobalPackRemoval> {
    let target = normalize_target_path(native_file)?;
    let target_locks = if dry_run {
        Vec::new()
    } else {
        vec![acquire_target_lock(paths, &target)?]
    };
    let snapshot = target_snapshot(&target)?;
    let existing = snapshot.content.clone().unwrap_or_default();
    let mut rendered = existing.clone();
    let mut lock = store::read_user_lock(paths)?;
    let mut lock_changed = false;
    let mut operations = Vec::new();
    // Another configured target still uses the file only when its current
    // native instruction file resolves to it; an entry can list a target
    // whose file linked here once and no longer does.
    let file = physical_target(&target);
    let reaching = configured_targets
        .iter()
        .filter(|configured| configured.id != target_id)
        .filter(|configured| {
            crate::target::native_instruction_file_for_target(configured)
                .ok()
                .flatten()
                .is_some_and(|native| physical_target(&native) == file)
        })
        .map(|configured| configured.id.clone())
        .collect::<BTreeSet<_>>();
    let remaining = |id: &String| reaching.contains(id);
    // Built-in providers' files are told apart without the configured
    // targets, as in a global disable.
    let file_binding = |entry: &LockedInstructionPack| {
        is_explicit_file_binding(paths, entry, &[])
            && is_explicit_file_binding(paths, entry, configured_targets)
    };
    for pack_ref in global_packs {
        let (source_id, pack_id) = parse_pack_selector(pack_ref)?;
        let reaches = |entry: &LockedInstructionPack| {
            entry.source_id == source_id
                && entry.pack_id == pack_id
                && targets_match(paths, entry, &target)
        };
        // Entries that still need the block once this target is gone: an
        // explicit file binding, or a delivery to another configured target.
        let kept = (0..lock.active_instruction_packs.len())
            .filter(|&index| {
                let entry = &lock.active_instruction_packs[index];
                reaches(entry)
                    && (file_binding(entry) || entry.logical_targets.iter().any(remaining))
            })
            .collect::<Vec<_>>();
        let removal = if kept.is_empty() {
            plan_pack_removal(
                paths, false, pack_ref, &source_id, &pack_id, &target, &rendered, &lock, dry_run,
            )?
        } else {
            lock_changed |= carry_render_provenance(
                &rendered,
                &marker_id(&source_id, &pack_id),
                &kept,
                &mut lock.active_instruction_packs,
                reaches,
            );
            let retires = lock
                .active_instruction_packs
                .iter()
                .enumerate()
                .any(|(index, entry)| reaches(entry) && !kept.contains(&index));
            let mut files = Vec::new();
            let mut targets = Vec::new();
            for entry in kept
                .iter()
                .map(|&index| &lock.active_instruction_packs[index])
            {
                if file_binding(entry) {
                    files.push(lock_entry_target_path(paths, &entry.target));
                } else {
                    targets.extend(
                        entry
                            .logical_targets
                            .iter()
                            .filter(|id| remaining(id))
                            .cloned(),
                    );
                }
            }
            files.sort();
            files.dedup();
            targets.sort();
            targets.dedup();
            let mut users = Vec::new();
            if !files.is_empty() {
                let quoted = files
                    .iter()
                    .map(|file| crate::error::shell_quote_path(file))
                    .collect::<Vec<_>>();
                users.push(format!(
                    "the explicit file binding of {}",
                    quoted.join(", ")
                ));
            }
            if !targets.is_empty() {
                users.push(format!("target {}", targets.join(", ")));
            }
            let pack = format!("{source_id}:{pack_id}");
            let hint = files
                .iter()
                .map(|file| {
                    store::dalo_command(
                        &paths.root,
                        &format!(
                            "instructions disable {pack} {}",
                            crate::error::shell_quote_path(file)
                        ),
                    )
                })
                .collect::<Vec<_>>();
            let hint = if hint.is_empty() {
                String::new()
            } else {
                format!("; to remove it there too, run: {}", hint.join("; "))
            };
            PackRemovalPlan {
                rendered: None,
                action: if retires { "disabled" } else { "unchanged" }.to_owned(),
                warning: Some(format!(
                    "the block stays because {} still uses it{hint}",
                    users.join(" and ")
                )),
            }
        };
        for (index, entry) in lock.active_instruction_packs.iter_mut().enumerate() {
            if kept.contains(&index) && !file_binding(entry) {
                let before = entry.logical_targets.len();
                entry.logical_targets.retain(|id| id != target_id);
                lock_changed |= entry.logical_targets.len() != before;
            }
        }
        let mut index = 0;
        let before = lock.active_instruction_packs.len();
        lock.active_instruction_packs.retain(|entry| {
            let retired = reaches(entry) && !kept.contains(&index);
            index += 1;
            !retired
        });
        lock_changed |= lock.active_instruction_packs.len() != before;
        if let Some(next) = removal.rendered {
            rendered = next;
        }
        if removal.action != "unchanged" || removal.warning.is_some() {
            operations.push(InstructionTargetOperationReport {
                logical_targets: vec![target_id.to_owned()],
                target: target.clone(),
                action: removal.action,
                warning: removal.warning,
            });
        }
    }
    if dry_run {
        return Ok(GlobalPackRemoval {
            operations,
            rollback: None,
        });
    }
    let mut prepared = vec![PreparedInstructionMutation {
        logical_targets: vec![target_id.to_owned()],
        target,
        snapshot,
        rendered: (rendered != existing).then_some(rendered),
        action: "disabled".to_owned(),
        warning: None,
    }];
    let written = apply_prepared_target_writes(prepared.as_mut_slice())?;
    let lock_undo = if lock_changed {
        match store::write_user_lock_with_undo(paths, &lock) {
            Ok(undo) => Some(undo),
            Err(error) => return Err(rollback_prepared_target_writes(&prepared, &written, error)),
        }
    } else {
        None
    };
    Ok(GlobalPackRemoval {
        operations,
        rollback: Some(GlobalPackRemovalRollback {
            target: InstructionRefreshRollback {
                prepared,
                written,
                _target_locks: target_locks,
            },
            lock: lock_undo,
        }),
    })
}

/// What disabling one pack does to one instruction file's content.
struct PackRemovalPlan {
    /// The content without the pack's block, when the block is removed.
    rendered: Option<String>,
    action: String,
    warning: Option<String>,
}

/// Plans removing one pack's managed block from `existing`, the current
/// content of `target`. A block Dalo cannot prove it rendered, or one with
/// ambiguous boundaries, is left untouched with a warning; its lock entry is
/// still removed by the caller.
#[allow(clippy::too_many_arguments)]
fn plan_pack_removal(
    paths: &StorePaths,
    named_file: bool,
    selector: &str,
    source_id: &str,
    pack_id: &str,
    target: &Path,
    existing: &str,
    lock: &crate::lockfile::UserLock,
    dry_run: bool,
) -> DaloResult<PackRemovalPlan> {
    let marker_id = marker_id(source_id, pack_id);
    let named = named_file_matcher(paths, &lock.active_instruction_packs, target);
    let matches = |entry: &LockedInstructionPack| {
        if named_file {
            named(entry)
        } else {
            targets_match(paths, entry, target)
        }
    };
    let entries = lock
        .active_instruction_packs
        .iter()
        .filter(|entry| entry.source_id == source_id && entry.pack_id == pack_id && matches(entry))
        .collect::<Vec<_>>();
    let line_ending = line_ending_for(existing);
    let is_dalo =
        |block: &str| block_text_is_dalo_rendered(paths, selector, &entries, block, line_ending);
    let (block, malformed_error) = match find_block_known(existing, &marker_id, &is_dalo) {
        Ok(Some(span)) if !is_dalo(&existing[span.0..span.1]) => {
            (None, Some(unowned_block(&marker_id).to_string()))
        }
        Ok(block) => (block, None),
        Err(error) => (None, Some(error.to_string())),
    };
    let has_block = block.is_some();
    let has_lock_entry = !entries.is_empty();
    let warning = malformed_error.map(|error| {
        let lock_action = if has_lock_entry {
            if dry_run {
                "the lock entry would be removed"
            } else {
                "the lock entry was removed"
            }
        } else {
            "no matching lock entry was found"
        };
        format!("{error}; target left untouched and {lock_action}")
    });
    let rendered = if warning.is_none() && has_block {
        let verified = block.map(|(start, end)| &existing[start..end]);
        Some(remove_block_known(existing, &marker_id, &|candidate| {
            Some(candidate) == verified
        })?)
    } else {
        None
    };
    Ok(PackRemovalPlan {
        rendered,
        action: if has_block || has_lock_entry {
            "disabled".to_owned()
        } else {
            "unchanged".to_owned()
        },
        warning,
    })
}

/// Disable one pack across de-duplicated logical target destinations.
///
/// The decision is made per lock entry, not per file. Every entry of the
/// pack that delivers it to a logical target, including an orphan whose
/// target left `config.toml`, is retired when it reaches one of the
/// destination files. An explicit file binding, such as a project
/// `./AGENTS.md` that a target's instruction file links to, is never
/// retired here; the block stays in a file while such a binding still
/// reaches it. A file binding that names a target's instruction file by its
/// own path counts as that target's delivery and is retired with it.
pub fn disable_pack_for_targets(
    paths: &StorePaths,
    selector: &str,
    destinations: &[crate::target::InstructionFileDestination],
    dry_run: bool,
) -> DaloResult<InstructionPackBatchReport> {
    disable_pack_for_destinations(paths, selector, destinations, &[], None, dry_run)
}

/// [`disable_pack_for_targets`] with the configured targets, when the
/// caller already read them.
///
/// Without them, `state.toml` is read only to tell whether a file binding
/// that names no built-in provider's instruction file names a configured
/// target's, and a `state.toml` that cannot be read then counts as no
/// configured target: the binding is kept, which leaves its block in place.
/// A `--target` disable reaches built-in targets only, so it never fails
/// on `state.toml`.
///
/// The entries that reach an `untouched` destination are retired like the
/// others, except explicit file bindings, but that file is neither read
/// nor written: it is gone or no longer a readable and writable file. Its report warns
/// that it was left as it is.
fn disable_pack_for_destinations(
    paths: &StorePaths,
    selector: &str,
    destinations: &[crate::target::InstructionFileDestination],
    untouched: &[crate::target::InstructionFileDestination],
    configured_targets: Option<&[crate::store::TargetState]>,
    dry_run: bool,
) -> DaloResult<InstructionPackBatchReport> {
    if destinations.is_empty() && untouched.is_empty() {
        return Err(DaloError::InvalidArgument {
            reason: "at least one instruction target is required".to_owned(),
        });
    }
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    let destinations = physical_destinations(destinations)?;
    let mut lock = store::read_user_lock(paths)?;
    let state_targets = std::cell::OnceCell::new();
    let configured_targets = || {
        configured_targets.unwrap_or_else(|| {
            state_targets.get_or_init(|| {
                store::read_state(paths)
                    .map(|state| state.targets)
                    .unwrap_or_default()
            })
        })
    };
    let targets = destinations
        .iter()
        .map(|destination| normalize_target_path(&destination.path))
        .collect::<DaloResult<Vec<_>>>()?;
    // `physical_destinations` merged paths by the file they name, which for
    // a missing file is its resolved folder plus its name. Entries are matched
    // the same way, or the entry of a merged path that cannot be
    // canonicalized would outlive its block.
    let files = targets
        .iter()
        .map(|target| store::comparable_path(target))
        .collect::<Vec<_>>();
    let entry_path = |entry: &LockedInstructionPack| {
        normalize_target_path(&lock_entry_target_path(paths, &entry.target))
    };
    let reaches = |entry: &LockedInstructionPack, index: usize| {
        entry.source_id == source_id
            && entry.pack_id == pack_id
            && (targets_match(paths, entry, &targets[index])
                || entry_path(entry).is_ok_and(|target| {
                    store::comparable_path(&target) == files[index]
                        || crate::target::names_one_missing_entry(&target, &targets[index])
                }))
    };
    // Built-in providers' files are told apart without `state.toml`.
    let file_binding = |entry: &LockedInstructionPack| {
        is_explicit_file_binding(paths, entry, &[])
            && is_explicit_file_binding(paths, entry, configured_targets())
    };
    let retired_at =
        |entry: &LockedInstructionPack, index: usize| reaches(entry, index) && !file_binding(entry);
    let untouched_files = untouched
        .iter()
        .map(|destination| {
            normalize_target_path(&destination.path).map(|path| store::comparable_path(&path))
        })
        .collect::<DaloResult<Vec<_>>>()?;
    let retired_untouched = |entry: &LockedInstructionPack| {
        entry.source_id == source_id
            && entry.pack_id == pack_id
            && !file_binding(entry)
            && (untouched
                .iter()
                .any(|destination| targets_match(paths, entry, &destination.path))
                || entry_path(entry)
                    .is_ok_and(|target| untouched_files.contains(&store::comparable_path(&target))))
    };
    let disabled = |entry: &LockedInstructionPack| {
        (0..targets.len()).any(|index| retired_at(entry, index)) || retired_untouched(entry)
    };

    let mut prepared = Vec::with_capacity(destinations.len());
    let mut target_locks = Vec::with_capacity(destinations.len());
    let mut provenance_changed = false;
    for (index, (destination, target)) in destinations.iter().zip(&targets).enumerate() {
        if !dry_run {
            target_locks.push(acquire_target_lock(paths, target)?);
        }
        let snapshot = target_snapshot(target)?;
        let kept = (0..lock.active_instruction_packs.len())
            .filter(|&kept| {
                let entry = &lock.active_instruction_packs[kept];
                reaches(entry, index) && file_binding(entry)
            })
            .collect::<Vec<_>>();
        let mut kept_for = kept
            .iter()
            .map(|&kept| lock_entry_target_path(paths, &lock.active_instruction_packs[kept].target))
            .collect::<Vec<_>>();
        kept_for.sort();
        kept_for.dedup();
        let removal = if kept_for.is_empty() {
            let existing = snapshot.content.clone().unwrap_or_default();
            let mut removal = plan_pack_removal(
                paths, false, selector, &source_id, &pack_id, target, &existing, &lock, dry_run,
            )?;
            // An entry recorded under another spelling of this file, such
            // as a deleted case-only alias, is retired here too.
            if removal.action == "unchanged"
                && lock
                    .active_instruction_packs
                    .iter()
                    .any(|entry| retired_at(entry, index))
            {
                "disabled".clone_into(&mut removal.action);
            }
            removal
        } else {
            // Another binding of the pack still needs this file's block.
            // Only the entries of the disabled logical targets go; the
            // block stays as it is.
            let retires = lock
                .active_instruction_packs
                .iter()
                .any(|entry| retired_at(entry, index));
            provenance_changed |= carry_render_provenance(
                snapshot.content.as_deref().unwrap_or_default(),
                &marker_id(&source_id, &pack_id),
                &kept,
                &mut lock.active_instruction_packs,
                |entry| reaches(entry, index),
            );
            let pack = pack_ref(&source_id, &pack_id);
            let files = kept_for
                .iter()
                .map(|path| crate::error::shell_quote_path(path))
                .collect::<Vec<_>>();
            let commands = files
                .iter()
                .map(|file| {
                    store::dalo_command(&paths.root, &format!("instructions disable {pack} {file}"))
                })
                .collect::<Vec<_>>();
            PackRemovalPlan {
                rendered: None,
                action: if retires { "disabled" } else { "unchanged" }.to_owned(),
                warning: Some(format!(
                    "the block stays because the explicit file binding of {} still uses it; to remove it there too, run: {}",
                    files.join(", "),
                    commands.join("; ")
                )),
            }
        };
        prepared.push(PreparedInstructionMutation {
            logical_targets: destination.logical_targets.clone(),
            target: target.clone(),
            snapshot,
            rendered: removal.rendered,
            action: removal.action,
            warning: removal.warning,
        });
    }
    // A kept binding that took over the render its block holds changes the
    // lock even when no entry retires.
    let lock_changed = provenance_changed || lock.active_instruction_packs.iter().any(&disabled);
    lock.active_instruction_packs
        .retain(|entry| !disabled(entry));
    if !dry_run {
        if lock_changed {
            apply_prepared_instruction_mutations(paths, prepared.as_mut_slice(), &lock)?;
        } else {
            apply_prepared_target_writes(prepared.as_mut_slice())?;
        }
    }
    let lock_action = if dry_run {
        "its lock entry would be removed"
    } else {
        "its lock entry was removed"
    };
    let operations = prepared
        .into_iter()
        .map(PreparedInstructionMutation::into_report)
        .chain(untouched.iter().map(|destination| {
            InstructionTargetOperationReport {
                logical_targets: destination.logical_targets.clone(),
                target: destination.path.clone(),
                action: "disabled".to_owned(),
                warning: Some(format!(
                    "{} is missing or no longer a readable and writable file; it was left untouched and {lock_action}",
                    crate::error::shell_quote_path(&destination.path)
                )),
            }
        }))
        .collect();
    drop(target_locks);
    Ok(InstructionPackBatchReport {
        pack_id,
        source_id,
        operations,
        skipped_targets: Vec::new(),
        global: false,
        dry_run,
    })
}

/// Whether `entry` is an explicit file binding: it delivers its pack to no
/// logical target, and its own path, as recorded, is neither a built-in
/// provider's instruction file nor one of `targets`'. A file binding that
/// names such a file, as older locks recorded global deliveries, counts as
/// that target's delivery.
fn is_explicit_file_binding(
    paths: &StorePaths,
    entry: &LockedInstructionPack,
    targets: &[crate::store::TargetState],
) -> bool {
    entry.logical_targets.is_empty()
        && !crate::target::names_native_instruction_file(
            &lock_entry_target_path(paths, &entry.target),
            targets,
        )
}

/// Gives the kept bindings of a block that stays in the file the render
/// provenance the block actually holds.
///
/// A kept binding verifies the block against its own render hash on the
/// next sync, status, or doctor run. Several bindings can reach one file,
/// for example a global delivery and project files linked to it, and the
/// file holds only the render of whichever wrote it last. So every entry
/// that reaches the file, kept or retiring, is searched for the one whose
/// recorded render hash matches the block, and every kept entry whose hash
/// does not match takes over that entry's hash, commit, and version. A
/// block that matches no recorded hash, or whose markers are ambiguous, is
/// not adopted. Returns whether any kept entry changed.
fn carry_render_provenance(
    content: &str,
    marker: &str,
    kept: &[usize],
    entries: &mut [LockedInstructionPack],
    reaches_file: impl Fn(&LockedInstructionPack) -> bool,
) -> bool {
    let candidates = entries
        .iter()
        .filter(|entry| reaches_file(entry))
        .cloned()
        .collect::<Vec<_>>();
    let recorded = |block: &str| {
        let hash = block_sha256(block);
        candidates
            .iter()
            .find(|entry| entry.rendered_block_hash.as_deref() == Some(hash.as_str()))
    };
    let Ok(Some((start, end))) =
        find_block_known(content, marker, &|block| recorded(block).is_some())
    else {
        return false;
    };
    let block = &content[start..end];
    let Some(source) = recorded(block) else {
        return false;
    };
    let mut changed = false;
    for &index in kept {
        let entry = &mut entries[index];
        if entry.rendered_block_hash != source.rendered_block_hash {
            entry
                .rendered_block_hash
                .clone_from(&source.rendered_block_hash);
            entry.commit.clone_from(&source.commit);
            entry.version.clone_from(&source.version);
            changed = true;
        }
    }
    changed
}

#[derive(Debug)]
struct PendingPackRefresh {
    entry_index: usize,
    old_body: String,
    pack: InstructionPack,
    provenance: PendingPackRefreshProvenance,
}

#[derive(Debug)]
enum PendingPackRefreshProvenance {
    Local {
        updated_entry_index: usize,
        recorded_block_hash: Option<String>,
    },
    Source {
        updated_entry_index: usize,
        previous_commit: String,
        commit: String,
    },
}

/// Everything one sync does to one physical instruction file.
///
/// Lock entries and destinations are grouped by the file they resolve to,
/// not by their spelling: two paths to the same file, for example through
/// a symlink, are read, rendered and written once. Each entry keeps its own
/// path in the lock and in the report.
#[derive(Debug, Default)]
struct PendingInstructionTargetSync {
    /// Every path of this file that an entry or destination names; each is
    /// locked before the file is read.
    paths: BTreeSet<PathBuf>,
    deliveries: Vec<(ResolvedInstructionPack, Vec<String>, PathBuf)>,
    refreshes: Vec<PendingPackRefresh>,
    removal_entry_indexes: Vec<usize>,
}

/// Merges destinations that name one physical file, such as a target's
/// instruction file linked to another target's, keeping the first path and
/// every logical target. Each file is then locked, read and written once: a
/// second lock on the same lock file would wait for the first forever.
fn physical_destinations(
    destinations: &[crate::target::InstructionFileDestination],
) -> DaloResult<Vec<crate::target::InstructionFileDestination>> {
    let mut merged = Vec::<(PathBuf, crate::target::InstructionFileDestination)>::new();
    for destination in destinations {
        let file = store::comparable_path(&normalize_target_path(&destination.path)?);
        // A missing file and its deleted case-only alias are one file too.
        match merged.iter_mut().find(|(other, _)| {
            *other == file || crate::target::names_one_missing_entry(other, &file)
        }) {
            Some((_, existing)) => {
                existing
                    .logical_targets
                    .extend(destination.logical_targets.iter().cloned());
                existing.logical_targets.sort();
                existing.logical_targets.dedup();
            }
            None => merged.push((file, destination.clone())),
        }
    }
    Ok(merged
        .into_iter()
        .map(|(_, destination)| destination)
        .collect())
}

/// The file `path` resolves to, which groups writes to one file reached
/// through several paths. A path that cannot be resolved, such as a missing
/// file, stands for itself.
fn physical_target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Reconcile source-backed packs and migrate legacy local packs in the user lock.
///
/// Source approval is checked again on every sync. The previously rendered
/// managed block must still match its immutable source revision before Dalo
/// will replace it, so revoked trust or external block edits fail closed.
/// Local packs retain their lock provenance and only migrate blocks that match
/// Dalo's exact legacy rendering.
/// Packs owned by manifest-derived sources removed in the same sync are
/// deactivated inside the same target-and-lock transaction.
pub fn refresh_active_packs(
    paths: &StorePaths,
    sources: &[SourceConfig],
    approvals: &[ApprovalRecord],
    active: &[LockedInstructionPack],
    removed_source_ids: &BTreeSet<String>,
    dry_run: bool,
) -> DaloResult<InstructionSyncResult> {
    sync_instruction_changes(
        paths,
        sources,
        approvals,
        active,
        removed_source_ids,
        &BTreeSet::new(),
        &[],
        dry_run,
    )
}

// Prepare refreshes, removals and new deliveries under one lock per file.
// Nothing is written until every pack and destination has been validated.
#[allow(clippy::too_many_arguments)]
fn sync_instruction_changes(
    paths: &StorePaths,
    sources: &[SourceConfig],
    approvals: &[ApprovalRecord],
    active: &[LockedInstructionPack],
    removed_source_ids: &BTreeSet<String>,
    orphans: &BTreeSet<usize>,
    deliveries: &[crate::store_migration::PlannedInstructionDelivery],
    dry_run: bool,
) -> DaloResult<InstructionSyncResult> {
    let mut updated = active
        .iter()
        .filter(|entry| !removed_source_ids.contains(&entry.source_id))
        .cloned()
        .collect::<Vec<_>>();
    let mut grouped = BTreeMap::<PathBuf, PendingInstructionTargetSync>::new();
    let mut removal_operations = Vec::new();

    for (entry_index, entry) in active.iter().enumerate() {
        if removed_source_ids.contains(&entry.source_id) {
            let target = lock_entry_target_path(paths, &entry.target);
            let pending = grouped.entry(physical_target(&target)).or_default();
            pending.removal_entry_indexes.push(entry_index);
            pending.paths.insert(target);
            continue;
        }
        if orphans.contains(&entry_index) {
            // Every target of this block left config.toml. Sync never removes
            // it on its own: the block and its lock entry stay as they are and
            // stop being refreshed until a person decides what happens to
            // them.
            removal_operations.push(InstructionRemovalOperation {
                source_id: entry.source_id.clone(),
                pack_id: entry.pack_id.clone(),
                target: lock_entry_target_path(paths, &entry.target),
                action: "left_in_place".to_owned(),
                warning: Some(ORPHAN_LEFT_IN_PLACE_WARNING.to_owned()),
            });
            continue;
        }
        let (old_body, pack, provenance) = if entry.source_id == "local" {
            let pack = read_local_pack(paths, &entry.pack_id)?;
            let updated_entry_index = active[..entry_index]
                .iter()
                .filter(|candidate| !removed_source_ids.contains(&candidate.source_id))
                .count();
            (
                pack.body.clone(),
                pack,
                PendingPackRefreshProvenance::Local {
                    updated_entry_index,
                    recorded_block_hash: entry.rendered_block_hash.clone(),
                },
            )
        } else {
            let source = sources
                .iter()
                .find(|source| source.id == entry.source_id)
                .ok_or_else(|| {
                    DaloError::StateError {
                        reason: format!(
                            "active instruction pack `{}` references missing source `{}`; restore the source or disable the pack",
                            pack_ref(&entry.source_id, &entry.pack_id),
                            entry.source_id
                        ),
                    }
                })?;
            if !source.enabled {
                return Err(DaloError::StateError {
                    reason: format!(
                        "active instruction pack `{}` references disabled source `{}`; enable the source or disable the pack",
                        pack_ref(&entry.source_id, &entry.pack_id),
                        source.id
                    ),
                });
            }
            ensure_instruction_source_approved(paths, source, approvals, Some(&entry.pack_id))?;

            let previous_commit = entry.commit.clone().ok_or_else(|| DaloError::StateError {
                reason: format!(
                    "active instruction pack `{}` has no immutable source provenance; review and re-enable the pack",
                    pack_ref(&entry.source_id, &entry.pack_id)
                ),
            })?;
            let commit = validate_source_pack(paths, source, &entry.pack_id, None)?;
            let pack = read_source_pack(source, &entry.pack_id)?;
            let relative_path = source
                .subpath
                .as_deref()
                .unwrap_or_else(|| Path::new(""))
                .join("instructions")
                .join(format!("{}.md", entry.pack_id));
            let old_body = if previous_commit == commit {
                pack.body.clone()
            } else {
                git::read_file_at_commit(&source.path, &previous_commit, &relative_path).map_err(
                    |error| DaloError::StateError {
                        reason: format!(
                            "could not verify the previously rendered revision of `{}`: {error}; restore the source history or review and re-enable the pack",
                            pack_ref(&entry.source_id, &entry.pack_id)
                        ),
                    },
                )?
            };
            let updated_entry_index = active[..entry_index]
                .iter()
                .filter(|candidate| !removed_source_ids.contains(&candidate.source_id))
                .count();
            (
                old_body,
                pack,
                PendingPackRefreshProvenance::Source {
                    updated_entry_index,
                    previous_commit,
                    commit,
                },
            )
        };
        let target = lock_entry_target_path(paths, &entry.target);
        let pending = grouped.entry(physical_target(&target)).or_default();
        pending.refreshes.push(PendingPackRefresh {
            entry_index,
            old_body,
            pack,
            provenance,
        });
        pending.paths.insert(target);
    }

    let mut resolved = BTreeMap::new();
    for delivery in deliveries {
        let pack = match resolved.entry(&delivery.pack_ref) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(resolve_pack(paths, &delivery.pack_ref)?)
            }
            std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
        };
        let target = normalize_target_path(&delivery.target_file)?;
        let pending = grouped.entry(physical_target(&target)).or_default();
        if !pending
            .deliveries
            .iter()
            .any(|(other, _, _)| other.source_id == pack.source_id && other.pack.id == pack.pack.id)
        {
            pending.deliveries.push((
                pack.clone(),
                delivery.logical_targets.clone(),
                target.clone(),
            ));
        }
        pending.paths.insert(target);
    }

    let mut operations = Vec::new();
    let mut prepared = Vec::with_capacity(grouped.len());
    let mut target_locks = Vec::with_capacity(grouped.len());
    for (file, pending) in grouped {
        if !dry_run {
            for path in &pending.paths {
                target_locks.push(acquire_target_lock(paths, path)?);
            }
        }
        // The file itself is read and written once, whichever path led here.
        let snapshot = target_snapshot(&file)?;
        let existing = snapshot.content.clone().unwrap_or_default();
        let mut rendered = existing.clone();
        let line_ending = line_ending_for(&existing);

        for entry_index in pending.removal_entry_indexes {
            let entry = &active[entry_index];
            let target = lock_entry_target_path(paths, &entry.target);
            let marker = lock_marker_id(entry);
            let selector = pack_ref(&entry.source_id, &entry.pack_id);
            let line_ending = line_ending_for(&rendered);
            let is_dalo = |block: &str| {
                block_text_is_dalo_rendered(paths, &selector, &[entry], block, line_ending)
            };
            let (action, warning) = match find_block_known(&rendered, &marker, &is_dalo) {
                Ok(Some((start, end))) => {
                    let verified = rendered[start..end].to_owned();
                    if !is_dalo(&verified) {
                        return Err(unowned_block(&marker));
                    }
                    rendered = remove_block_known(&rendered, &marker, &|block| block == verified)?;
                    ("removed".to_owned(), None)
                }
                Ok(None) => (
                    "lock_removed".to_owned(),
                    Some("managed block was already missing; removed its lock entry".to_owned()),
                ),
                Err(error) => return Err(error),
            };
            removal_operations.push(InstructionRemovalOperation {
                source_id: entry.source_id.clone(),
                pack_id: entry.pack_id.clone(),
                target,
                action,
                warning,
            });
        }

        for refresh in pending.refreshes {
            let entry = &active[refresh.entry_index];
            let target = lock_entry_target_path(paths, &entry.target);
            let marker = lock_marker_id(entry);
            let expected = render_pack_managed_block_with_line_ending(
                &marker,
                &refresh.old_body,
                line_ending,
            )?;
            let legacy_expected = render_legacy_pack_managed_block_with_line_ending(
                &marker,
                &refresh.old_body,
                line_ending,
            )?;
            let is_known_render = |block: &str| {
                block == expected
                    || block == legacy_expected
                    || entry
                        .rendered_block_hash
                        .as_deref()
                        .is_some_and(|hash| hash == block_sha256(block))
            };
            let Some((start, end)) = find_block_known(&existing, &marker, &is_known_render)? else {
                let pack = pack_ref(&entry.source_id, &entry.pack_id);
                return Err(DaloError::StateError {
                    reason: format!(
                        "managed block for `{pack}` is missing from `{}`; restore it in that file with `dalo instructions enable {pack} {}`, or run `dalo status` for other options",
                        target.display(),
                        crate::error::shell_quote_argument(&target.to_string_lossy())
                    ),
                });
            };
            let actual = &existing[start..end];
            let needs_metadata_migration = actual != expected && actual == legacy_expected;
            let local_matches_recorded_render = matches!(
                &refresh.provenance,
                PendingPackRefreshProvenance::Local {
                    recorded_block_hash: Some(recorded_hash),
                    ..
                } if block_sha256(actual) == *recorded_hash
            );
            if actual != expected && !needs_metadata_migration && !local_matches_recorded_render {
                let pack = pack_ref(&entry.source_id, &entry.pack_id);
                let keep = match edited_block_keep_option(
                    paths,
                    &entry.source_id,
                    &entry.pack_id,
                    &target,
                ) {
                    KeepEditedBlock::CopyIntoLocalPack(pack_file) => {
                        format!("copy the edit into `{}` to keep it", pack_file.display())
                    }
                    KeepEditedBlock::Adopt => format!(
                        "keep it as a local pack with `dalo instructions adopt {pack} {}`",
                        crate::error::shell_quote_argument(&target.to_string_lossy())
                    ),
                    KeepEditedBlock::CopyOut(reason) => format!(
                        "to keep it, copy the edited text out of the file into a pack of your own (adoption is unavailable: {reason})"
                    ),
                };
                return Err(DaloError::StateError {
                    reason: format!(
                        "managed block for `{pack}` in `{}` changed outside Dalo, so sync stopped; {keep}, or discard the edit in this file only with `dalo instructions enable {pack} {}`. `dalo status` lists the exact commands",
                        target.display(),
                        crate::error::shell_quote_argument(&target.to_string_lossy())
                    ),
                });
            }

            let source_changed = match &refresh.provenance {
                PendingPackRefreshProvenance::Local { .. } => {
                    actual != expected && local_matches_recorded_render
                }
                PendingPackRefreshProvenance::Source {
                    previous_commit,
                    commit,
                    ..
                } => previous_commit != commit,
            };
            if source_changed || needs_metadata_migration {
                let next_block = render_pack_managed_block_with_line_ending(
                    &marker,
                    &refresh.pack.body,
                    line_ending,
                )?;
                let next_hash = Some(block_sha256(&next_block));
                rendered =
                    render_pack_block_known(&rendered, &marker, &refresh.pack.body, &|block| {
                        block == actual
                    })?;
                match refresh.provenance {
                    PendingPackRefreshProvenance::Source {
                        updated_entry_index,
                        previous_commit,
                        commit,
                    } => {
                        updated[updated_entry_index].commit = Some(commit.clone());
                        updated[updated_entry_index].version = refresh.pack.version.clone();
                        updated[updated_entry_index].rendered_block_hash = next_hash;
                        operations.push(InstructionSyncOperation {
                            source_id: entry.source_id.clone(),
                            pack_id: entry.pack_id.clone(),
                            target,
                            action: if next_block == actual {
                                "unchanged".to_owned()
                            } else {
                                "refreshed".to_owned()
                            },
                            previous_commit,
                            commit,
                        });
                    }
                    PendingPackRefreshProvenance::Local {
                        updated_entry_index,
                        ..
                    } => {
                        updated[updated_entry_index].version = refresh.pack.version.clone();
                        updated[updated_entry_index].rendered_block_hash = next_hash;
                        operations.push(InstructionSyncOperation {
                            source_id: entry.source_id.clone(),
                            pack_id: entry.pack_id.clone(),
                            target,
                            action: if next_block == actual {
                                "unchanged".to_owned()
                            } else {
                                "refreshed".to_owned()
                            },
                            previous_commit: String::new(),
                            commit: String::new(),
                        });
                    }
                }
            } else {
                // The block matches the current rendering, so record that
                // rendering. This backfills a missing hash and also replaces a
                // stale one, for example after a local edit was copied into
                // its pack: the next pack change then refreshes the block
                // instead of reporting the old edit again.
                let updated_entry_index = match refresh.provenance {
                    PendingPackRefreshProvenance::Local {
                        updated_entry_index,
                        ..
                    }
                    | PendingPackRefreshProvenance::Source {
                        updated_entry_index,
                        ..
                    } => updated_entry_index,
                };
                let current_hash = block_sha256(actual);
                if updated[updated_entry_index].rendered_block_hash.as_deref()
                    != Some(current_hash.as_str())
                {
                    updated[updated_entry_index].rendered_block_hash = Some(current_hash);
                }
            }
        }

        for (resolved, logical_targets, target) in pending.deliveries {
            let marker = marker_id(&resolved.source_id, &resolved.pack.id);
            let next = render_pack_block(&rendered, &marker, &resolved.pack.body)?;
            // A marker alone cannot prove ownership after losing the lock.
            if next != rendered && find_block(&rendered, &marker)?.is_some() {
                let pack = pack_ref(&resolved.source_id, &resolved.pack.id);
                return Err(DaloError::StateError {
                    reason: format!(
                        "managed block for `{pack}` in `{}` changed outside Dalo or has no lock entry, so sync stopped instead of overwriting it; discard the edit in this file only with `dalo instructions enable {pack} {}`, or run `dalo status` for the other options",
                        target.display(),
                        crate::error::shell_quote_argument(&target.to_string_lossy())
                    ),
                });
            }
            rendered = next;
            let rendered_block_hash = Some(block_sha256(
                &render_pack_managed_block_with_line_ending(&marker, &resolved.pack.body, "\n")?,
            ));
            let commit_label = resolved.commit.clone().unwrap_or_default();
            updated.push(LockedInstructionPack {
                pack_id: resolved.pack.id.clone(),
                target: target.clone(),
                logical_targets,
                source_id: resolved.source_id.clone(),
                commit: resolved.commit.clone(),
                version: resolved.pack.version.clone(),
                rendered_block_hash,
            });
            operations.push(InstructionSyncOperation {
                source_id: resolved.source_id,
                pack_id: resolved.pack.id,
                target,
                action: if dry_run {
                    "planned".to_owned()
                } else {
                    "enabled".to_owned()
                },
                previous_commit: String::new(),
                commit: commit_label,
            });
        }
        prepared.push(PreparedInstructionMutation {
            logical_targets: Vec::new(),
            target: file,
            snapshot,
            rendered: (rendered != existing).then_some(rendered),
            action: "refreshed".to_owned(),
            warning: None,
        });
    }
    sort_instruction_lock_entries(&mut updated);
    operations.sort_by(|left, right| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.pack_id.cmp(&right.pack_id))
    });
    removal_operations.sort_by(|left, right| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.pack_id.cmp(&right.pack_id))
    });

    let rollback = if dry_run {
        None
    } else {
        let written = apply_prepared_target_writes(prepared.as_mut_slice())?;
        Some(InstructionRefreshRollback {
            prepared,
            written,
            _target_locks: target_locks,
        })
    };
    Ok(InstructionSyncResult {
        active_instruction_packs: updated,
        operations,
        removal_operations,
        skipped_targets: Vec::new(),
        rollback,
    })
}

/// Reconcile existing active packs and materialize any globally enabled
/// instruction packs (`config.instructions.global`) onto newly linked targets.
///
/// Blocks of global packs whose targets all left `config.toml` are never
/// removed here: they and their lock entries stay as they are and are no
/// longer refreshed. `dalo status`, `dalo next`, and doctor report them, and
/// only an explicit `dalo instructions` command removes them.
#[allow(clippy::too_many_arguments)]
pub fn sync_global_and_active_packs(
    paths: &StorePaths,
    sources: &[SourceConfig],
    approvals: &[ApprovalRecord],
    active: &[LockedInstructionPack],
    global_packs: &[String],
    linked_targets: &[crate::store::TargetState],
    removed_source_ids: &BTreeSet<String>,
    dry_run: bool,
) -> DaloResult<InstructionSyncResult> {
    if global_packs.is_empty() || crate::project::is_project_store(&paths.root) {
        return refresh_active_packs(
            paths,
            sources,
            approvals,
            active,
            removed_source_ids,
            dry_run,
        );
    }
    let linked = crate::target::resolve_linked_instruction_files(linked_targets)?;
    let orphans = orphaned_entry_indexes(
        paths,
        active,
        global_packs,
        linked_targets,
        &linked.destinations,
    );
    let mut entries = active.to_vec();
    let mut deliveries = Vec::new();
    for selector in global_packs {
        let (source_id, pack_id) = parse_pack_selector(selector)?;
        if removed_source_ids.contains(&source_id) {
            continue;
        }
        for destination in &linked.destinations {
            // An explicit file binding, such as a project file this
            // target's file links to, stays one: it never takes over the
            // target's delivery, or a later global disable would retire it.
            let same_pack = |entry: &LockedInstructionPack| {
                entry.source_id == source_id
                    && entry.pack_id == pack_id
                    && !is_explicit_file_binding(paths, entry, linked_targets)
            };
            // Prefer the entry recorded for this very path. Another entry
            // that only resolves to the same file, such as a removed
            // target's file swapped for a link to this one, keeps its own
            // logical targets instead of being taken over.
            let existing = entries
                .iter()
                .position(|entry| {
                    same_pack(entry)
                        && lock_entry_target_path(paths, &entry.target) == destination.path
                })
                .or_else(|| {
                    entries.iter().position(|entry| {
                        same_pack(entry) && targets_match(paths, entry, &destination.path)
                    })
                });
            if let Some(index) = existing {
                entries[index].logical_targets = destination.logical_targets.clone();
                // An explicit file binding of the same file kept the block
                // current while this entry was an orphan and was not
                // refreshed. The entry takes over the render the block
                // actually holds, or the refresh would read Dalo's own
                // render as an edit.
                let reaches_file = |entry: &LockedInstructionPack| {
                    entry.source_id == source_id
                        && entry.pack_id == pack_id
                        && targets_match(paths, entry, &destination.path)
                };
                if entries.iter().any(|entry| {
                    reaches_file(entry) && is_explicit_file_binding(paths, entry, linked_targets)
                }) && let Ok(content) = read_instruction_file(&destination.path)
                {
                    carry_render_provenance(
                        &content,
                        &marker_id(&source_id, &pack_id),
                        &[index],
                        &mut entries,
                        reaches_file,
                    );
                }
                continue;
            }
            // An explicit file binding that already reaches this file, for
            // example because the target's file links to it, keeps the
            // block current. The target's delivery is satisfied by it and
            // records no second entry for the same file.
            if entries.iter().any(|entry| {
                entry.source_id == source_id
                    && entry.pack_id == pack_id
                    && is_explicit_file_binding(paths, entry, linked_targets)
                    && targets_match(paths, entry, &destination.path)
            }) {
                continue;
            }
            deliveries.push(crate::store_migration::PlannedInstructionDelivery {
                pack_ref: format!("{source_id}:{pack_id}"),
                target_file: destination.path.clone(),
                logical_targets: destination.logical_targets.clone(),
            });
        }
    }
    let mut result = sync_instruction_changes(
        paths,
        sources,
        approvals,
        &entries,
        removed_source_ids,
        &orphans,
        &deliveries,
        dry_run,
    )?;
    result.skipped_targets = linked.skipped_targets;
    Ok(result)
}

const ORPHAN_LEFT_IN_PLACE_WARNING: &str = "every target of this block left config.toml; sync left the block and its lock entry untouched and no longer refreshes it. `dalo status` lists how to resolve it";

/// A global instruction block whose logical targets were all removed from
/// `config.toml` without `dalo target unlink`.
///
/// Sync leaves the block and its lock entry in place and stops refreshing
/// it; only an explicit `dalo instructions` command removes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrphanedInstructionBlock {
    /// Source that owns the pack.
    pub source_id: String,
    /// Pack ID.
    pub pack_id: String,
    /// Instruction file that holds the block, as recorded in the lock.
    pub target: PathBuf,
    /// Logical targets the block was rendered for, none of them configured.
    pub logical_targets: Vec<String>,
    /// What the file holds for the block now.
    pub block_state: OrphanedBlockState,
    /// Files of other bindings of the same pack that resolve to the same
    /// file as `target`, for example through a symlink. A command naming
    /// `target` would act on their block and lock entries too.
    #[serde(skip)]
    pub shared_with: Vec<PathBuf>,
    /// Whether the block no longer matches the render hash recorded in
    /// `lock.toml`. Set for an `edited` block, and for a `source_missing`
    /// one edited while its pack cannot be read; no command removes it.
    #[serde(skip)]
    pub edited: bool,
}

/// What an orphaned block's file holds for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OrphanedBlockState {
    /// The block matches what Dalo last rendered and the pack is unchanged.
    Current,
    /// The block matches what Dalo last rendered, but the pack changed since.
    /// Sync no longer refreshes it, so this is not reported as drift.
    Outdated,
    /// The block was edited outside Dalo.
    Edited,
    /// The block is gone from the file.
    Missing,
    /// The block's markers are damaged or ambiguous.
    Malformed,
    /// The pack cannot be read.
    SourceMissing,
}

impl OrphanedInstructionBlock {
    /// Whether `drift` describes this orphaned block.
    #[must_use]
    pub fn matches_drift(&self, drift: &InstructionBlockDrift) -> bool {
        self.source_id == drift.source_id
            && self.pack_id == drift.pack_id
            && self.target == drift.target
            && self.logical_targets == drift.logical_targets
    }
}

/// Blocks of global packs that sync stops on although no lock entry tracks
/// them.
///
/// Sync renders every global pack into the instruction file of each linked
/// target. Where that file has no lock entry for the pack but already holds
/// a block with the pack's markers that differs from the current rendering,
/// sync refuses to overwrite it, because nothing proves Dalo rendered that
/// text. `dalo instructions disable <pack> <file>` leaves such a block
/// behind when the block was edited. A pack that cannot be read is skipped:
/// sync fails on it for that reason first.
fn untracked_global_block_drifts(
    paths: &StorePaths,
    global_packs: &[String],
    active: &[LockedInstructionPack],
    destinations: &[crate::target::InstructionFileDestination],
) -> Vec<InstructionBlockDrift> {
    let mut drifts = Vec::new();
    for selector in global_packs {
        let Ok((source_id, pack_id)) = parse_pack_selector(selector) else {
            continue;
        };
        let mut resolved: Option<Option<ResolvedInstructionPack>> = None;
        let mut seen = BTreeSet::new();
        for destination in destinations {
            let tracked = active.iter().any(|entry| {
                entry.source_id == source_id
                    && entry.pack_id == pack_id
                    && targets_match(paths, entry, &destination.path)
            });
            if tracked || !seen.insert(physical_target(&destination.path)) {
                continue;
            }
            let Ok(content) = read_instruction_file(&destination.path) else {
                continue;
            };
            let marker = marker_id(&source_id, &pack_id);
            let drift = |kind, message: String| InstructionBlockDrift {
                source_id: source_id.clone(),
                pack_id: pack_id.clone(),
                target: destination.path.clone(),
                logical_targets: destination.logical_targets.clone(),
                kind,
                refreshable: false,
                edited: kind == InstructionBlockDriftKind::Stale,
                untracked: true,
                message,
            };
            // As in sync, a span that equals what the pack renders now is
            // never malformed: its content proves its boundaries.
            let found = find_block(&content, &marker).or_else(|error| {
                let Some(pack) = resolved
                    .get_or_insert_with(|| resolve_pack(paths, selector).ok())
                    .as_ref()
                else {
                    return Err(error);
                };
                let Ok(current) = render_pack_managed_block_with_line_ending(
                    &marker,
                    &pack.pack.body,
                    line_ending_for(&content),
                ) else {
                    return Err(error);
                };
                find_block_known(&content, &marker, &|existing| existing == current)
            });
            match found {
                Ok(None) => continue,
                Err(error) => {
                    drifts.push(drift(
                        InstructionBlockDriftKind::Malformed,
                        error.to_string(),
                    ));
                    continue;
                }
                Ok(Some(_)) => {}
            }
            let Some(pack) = resolved
                .get_or_insert_with(|| resolve_pack(paths, selector).ok())
                .as_ref()
            else {
                continue;
            };
            match render_pack_block(&content, &marker, &pack.pack.body) {
                Ok(next) if next == content => {}
                Ok(_) => drifts.push(drift(
                    InstructionBlockDriftKind::Stale,
                    "instruction block of a global pack has no lock entry and no longer matches the pack, so sync will not overwrite it".to_owned(),
                )),
                Err(error) => drifts.push(drift(
                    InstructionBlockDriftKind::Malformed,
                    error.to_string(),
                )),
            }
        }
    }
    drifts
}

/// Indexes into `active` of lock entries of global packs whose logical
/// targets are all gone from the configured targets.
///
/// A logical target still configured (even disabled), or a file still used
/// by a linked target, keeps the entry active, matching the conditional
/// cleanup of `dalo target unlink`. The lock cannot tell a delivery of the
/// global pack from an explicit `--target` binding, so neither is ever
/// removed on this basis.
fn orphaned_entry_indexes(
    paths: &StorePaths,
    active: &[LockedInstructionPack],
    global_packs: &[String],
    targets: &[crate::store::TargetState],
    destinations: &[crate::target::InstructionFileDestination],
) -> BTreeSet<usize> {
    let global_refs = global_packs
        .iter()
        .filter_map(|selector| canonical_pack_ref(selector).ok())
        .collect::<BTreeSet<_>>();
    active
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            !entry.logical_targets.is_empty()
                && global_refs.contains(&pack_ref(&entry.source_id, &entry.pack_id))
                && entry
                    .logical_targets
                    .iter()
                    .all(|target_id| !targets.iter().any(|target| &target.id == target_id))
                && !destinations
                    .iter()
                    .any(|destination| targets_match(paths, entry, &destination.path))
        })
        .map(|(index, _)| index)
        .collect()
}

/// Drift of the active blocks, and the orphaned global blocks of targets
/// removed from `config.toml`. Reads files but never writes.
///
/// An orphaned block whose only difference is a newer pack is not drift:
/// sync no longer refreshes it on purpose, and its `block_state` says
/// `outdated`. Any other drift of an orphaned block stays in the list,
/// described as such; it never stops a sync. Use
/// [`instruction_drift_recovery`] with the matching orphan to resolve it.
#[must_use]
pub fn review_instruction_blocks(
    paths: &StorePaths,
    sources: &[SourceConfig],
    global_packs: &[String],
    targets: &[crate::store::TargetState],
    active: &[LockedInstructionPack],
) -> (Vec<InstructionBlockDrift>, Vec<OrphanedInstructionBlock>) {
    let mut drifts = instruction_block_drifts(paths, sources, active);
    if global_packs.is_empty() || crate::project::is_project_store(&paths.root) {
        return (drifts, Vec::new());
    }
    let Ok(linked) = crate::target::resolve_linked_instruction_files(targets) else {
        return (drifts, Vec::new());
    };
    drifts.extend(untracked_global_block_drifts(
        paths,
        global_packs,
        active,
        &linked.destinations,
    ));
    drifts.sort_by(|left, right| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.pack_id.cmp(&right.pack_id))
    });
    let canonical_files = active
        .iter()
        .map(|entry| fs::canonicalize(lock_entry_target_path(paths, &entry.target)).ok())
        .collect::<Vec<_>>();
    let mut orphans =
        orphaned_entry_indexes(paths, active, global_packs, targets, &linked.destinations)
            .into_iter()
            .map(|index| {
                let entry = &active[index];
                // Shared by the file both resolve to, or by the path both
                // record, which also holds when the file is gone.
                let recorded = lock_entry_target_path(paths, &entry.target);
                let shared_with = active
                    .iter()
                    .enumerate()
                    .filter(|(other_index, other)| {
                        *other_index != index
                            && other.source_id == entry.source_id
                            && other.pack_id == entry.pack_id
                            && (lock_entry_target_path(paths, &other.target) == recorded
                                || canonical_files[index].as_ref().is_some_and(|canonical| {
                                    canonical_files[*other_index].as_ref() == Some(canonical)
                                }))
                    })
                    .map(|(_, other)| lock_entry_target_path(paths, &other.target))
                    .collect::<Vec<_>>();
                OrphanedInstructionBlock {
                    source_id: entry.source_id.clone(),
                    pack_id: entry.pack_id.clone(),
                    target: entry.target.clone(),
                    logical_targets: entry.logical_targets.clone(),
                    block_state: OrphanedBlockState::Current,
                    shared_with,
                    edited: false,
                }
            })
            .collect::<Vec<_>>();
    for orphan in &mut orphans {
        let Some(drift) = drifts.iter_mut().find(|drift| orphan.matches_drift(drift)) else {
            continue;
        };
        orphan.block_state = match drift.kind {
            InstructionBlockDriftKind::Stale if drift.refreshable => OrphanedBlockState::Outdated,
            InstructionBlockDriftKind::Stale => OrphanedBlockState::Edited,
            InstructionBlockDriftKind::Missing => OrphanedBlockState::Missing,
            InstructionBlockDriftKind::Malformed => OrphanedBlockState::Malformed,
            InstructionBlockDriftKind::SourceMissing => OrphanedBlockState::SourceMissing,
        };
        orphan.edited = drift.edited;
        drift.refreshable = false;
        drift.message = format!(
            "{}; every target of this block left config.toml, so sync leaves it in place and no longer refreshes it",
            drift.message
        );
    }
    drifts.retain(|drift| {
        !orphans.iter().any(|orphan| {
            orphan.block_state == OrphanedBlockState::Outdated && orphan.matches_drift(drift)
        })
    });
    orphans.sort_by(|left, right| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.pack_id.cmp(&right.pack_id))
    });
    (drifts, orphans)
}

/// The drifts sync acts on: every drift except those of orphaned blocks,
/// which sync no longer refreshes.
#[must_use]
pub fn maintained_block_drifts<'a>(
    drifts: &'a [InstructionBlockDrift],
    orphans: &[OrphanedInstructionBlock],
) -> Vec<&'a InstructionBlockDrift> {
    drifts
        .iter()
        .filter(|drift| !orphans.iter().any(|orphan| orphan.matches_drift(drift)))
        .collect()
}

/// How a person resolves an orphaned block that sync leaves in place.
///
/// Every option is a manual decision, so there is no single `command`.
/// When the block's markers are damaged or ambiguous, only a manual repair
/// is offered: a command would have to guess where the block ends.
#[must_use]
pub fn orphaned_block_recovery(
    paths: &StorePaths,
    orphan: &OrphanedInstructionBlock,
) -> InstructionDriftRecovery {
    let pack = pack_ref(&orphan.source_id, &orphan.pack_id);
    let file = lock_entry_target_path(paths, &orphan.target);
    let quoted_file = crate::error::shell_quote_argument(&file.to_string_lossy());
    let dalo = |arguments: &str| store::dalo_command(&paths.root, arguments);
    let disable = dalo(&format!("instructions disable {pack} {quoted_file}"));
    let enable = dalo(&format!("instructions enable {pack} {quoted_file}"));
    let targets = orphan
        .logical_targets
        .iter()
        .map(|target| format!("`{target}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let keep_text = format!(
        "keep the text and stop tracking it: delete the two Dalo marker lines in {quoted_file}, then run: {disable}"
    );
    // `disable` leaves an edited block as it is, so removing one is a
    // manual step.
    let remove_edited = format!(
        "remove the block, edits included: delete it from {quoted_file} by hand, then run: {disable}"
    );
    if orphan.shared_with.contains(&file) {
        // Another binding is recorded for this very path, for example a
        // project file the removed target's file linked to when the pack
        // was enabled. Every command naming the file would act on that
        // binding too, and no link separates the two.
        return InstructionDriftRecovery {
            problem: format!(
                "orphaned after {targets} left config.toml; another binding of this pack is recorded for {quoted_file} too and still uses its block, so sync leaves it in place and no command is safe here"
            ),
            blocks_sync: false,
            command: None,
            options: vec![
                "leave it: the other binding keeps the block, and this entry never stops sync"
                    .to_owned(),
            ],
        };
    }
    if !orphan.shared_with.is_empty() {
        // The file is also another binding's file. Every command naming it
        // would remove or re-render that binding's block and drop its lock
        // entry too, so only manual steps are offered.
        let others = orphan
            .shared_with
            .iter()
            .map(|other| crate::error::shell_quote_argument(&other.to_string_lossy()))
            .collect::<Vec<_>>()
            .join(", ");
        return InstructionDriftRecovery {
            problem: format!(
                "orphaned after {targets} left config.toml; {quoted_file} is the same file as {others} through a link, which another binding of this pack still uses, so sync leaves it in place and no command is safe here"
            ),
            blocks_sync: false,
            command: None,
            options: vec![
                "leave it: the other binding keeps the block, and this entry never stops sync"
                    .to_owned(),
                format!(
                    "stop tracking this entry only: make {quoted_file} a file of its own (for example remove the link), then run `{}` again to see the commands for it",
                    dalo("status")
                ),
            ],
        };
    }
    let (state, options) = match orphan.block_state {
        OrphanedBlockState::Missing => (
            "; the block is already gone from the file",
            vec![format!("forget it (the file stays as it is): {disable}")],
        ),
        OrphanedBlockState::Malformed => (
            "; its Dalo markers are damaged or ambiguous, so no command can tell where it ends",
            vec![format!(
                "repair by hand: delete the block in {quoted_file}, or fix its markers so each sits alone on its own line, then run: {disable}"
            )],
        ),
        OrphanedBlockState::Edited => (
            "; the block was edited outside Dalo",
            vec![
                keep_text,
                remove_edited,
                format!(
                    "keep it as a file binding that sync refreshes (discards the edit): {enable}"
                ),
            ],
        ),
        OrphanedBlockState::SourceMissing if orphan.edited => (
            "; its pack cannot be read, and the block was edited outside Dalo",
            vec![keep_text, remove_edited],
        ),
        OrphanedBlockState::SourceMissing => (
            "; its pack cannot be read",
            vec![keep_text, format!("remove the block: {disable}")],
        ),
        OrphanedBlockState::Current | OrphanedBlockState::Outdated => (
            if orphan.block_state == OrphanedBlockState::Outdated {
                "; the pack changed since"
            } else {
                ""
            },
            vec![
                keep_text,
                format!("remove the block: {disable}"),
                format!("keep it as a file binding that sync refreshes: {enable}"),
            ],
        ),
    };
    InstructionDriftRecovery {
        problem: format!(
            "orphaned after {targets} left config.toml{state}; sync leaves it in place and no longer refreshes it"
        ),
        blocks_sync: false,
        command: None,
        options,
    }
}

pub(crate) fn deliver_missing_blocks(
    paths: &StorePaths,
    deliveries: &[crate::store_migration::PlannedInstructionDelivery],
    dry_run: bool,
) -> DaloResult<InstructionSyncResult> {
    sync_instruction_changes(
        paths,
        &[],
        &[],
        &[],
        &BTreeSet::new(),
        &BTreeSet::new(),
        deliveries,
        dry_run,
    )
}

/// Remove active managed blocks and lock entries for sources being deleted.
///
/// Missing blocks drop their stale lock entries. Malformed blocks abort before
/// any write so the source and lock retain the ownership provenance needed for
/// recovery. Valid blocks across the same physical target are removed in one
/// conditional write.
pub fn remove_active_packs_for_sources(
    paths: &StorePaths,
    active: &[LockedInstructionPack],
    removed_source_ids: &BTreeSet<String>,
    dry_run: bool,
) -> DaloResult<InstructionSourceRemovalResult> {
    let mut retained = active
        .iter()
        .filter(|entry| !removed_source_ids.contains(&entry.source_id))
        .cloned()
        .collect::<Vec<_>>();
    // Grouped by the file each entry resolves to, so a file reached through
    // several paths is written once.
    let mut grouped = BTreeMap::<PathBuf, Vec<(PathBuf, &LockedInstructionPack)>>::new();
    for entry in active
        .iter()
        .filter(|entry| removed_source_ids.contains(&entry.source_id))
    {
        let target = lock_entry_target_path(paths, &entry.target);
        grouped
            .entry(physical_target(&target))
            .or_default()
            .push((target, entry));
    }

    let mut operations = Vec::new();
    let mut prepared = Vec::with_capacity(grouped.len());
    let mut target_locks = Vec::with_capacity(grouped.len());
    for (file, entries) in grouped {
        // Each path is locked once, in a stable order: a second lock on the
        // same lock file would wait for the first.
        let mut lock_paths = entries.iter().map(|(target, _)| target).collect::<Vec<_>>();
        lock_paths.sort();
        lock_paths.dedup();
        for path in lock_paths {
            target_locks.push(acquire_target_lock(paths, path)?);
        }
        let snapshot = target_snapshot(&file)?;
        let existing = snapshot.content.clone().unwrap_or_default();
        let mut rendered = existing.clone();
        for (target, entry) in entries {
            let marker = lock_marker_id(entry);
            let selector = pack_ref(&entry.source_id, &entry.pack_id);
            let line_ending = line_ending_for(&rendered);
            let is_dalo = |block: &str| {
                block_text_is_dalo_rendered(paths, &selector, &[entry], block, line_ending)
            };
            let (action, warning) = match find_block_known(&rendered, &marker, &is_dalo) {
                Ok(Some((start, end))) => {
                    let verified = rendered[start..end].to_owned();
                    if !is_dalo(&verified) {
                        return Err(unowned_block(&marker));
                    }
                    rendered = remove_block_known(&rendered, &marker, &|block| block == verified)?;
                    ("removed".to_owned(), None)
                }
                Ok(None) => (
                    "lock_removed".to_owned(),
                    Some("managed block was already missing; removed its lock entry".to_owned()),
                ),
                Err(error) => return Err(error),
            };
            operations.push(InstructionRemovalOperation {
                source_id: entry.source_id.clone(),
                pack_id: entry.pack_id.clone(),
                target,
                action,
                warning,
            });
        }
        prepared.push(PreparedInstructionMutation {
            logical_targets: Vec::new(),
            target: file,
            snapshot,
            rendered: (rendered != existing).then_some(rendered),
            action: "removed".to_owned(),
            warning: None,
        });
    }
    sort_instruction_lock_entries(&mut retained);
    operations.sort_by(|left, right| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.pack_id.cmp(&right.pack_id))
    });
    let rollback = if dry_run {
        None
    } else {
        let written = apply_prepared_target_writes(prepared.as_mut_slice())?;
        Some(InstructionRefreshRollback {
            prepared,
            written,
            _target_locks: target_locks,
        })
    };
    Ok(InstructionSourceRemovalResult {
        active_instruction_packs: retained,
        operations,
        rollback,
    })
}

#[derive(Debug)]
struct PreparedInstructionMutation {
    logical_targets: Vec<String>,
    target: PathBuf,
    snapshot: TargetSnapshot,
    rendered: Option<String>,
    action: String,
    warning: Option<String>,
}

impl PreparedInstructionMutation {
    fn into_report(self) -> InstructionTargetOperationReport {
        InstructionTargetOperationReport {
            logical_targets: self.logical_targets,
            target: self.target,
            action: self.action,
            warning: self.warning,
        }
    }
}

fn apply_prepared_instruction_mutations(
    paths: &StorePaths,
    prepared: &mut [PreparedInstructionMutation],
    lock: &crate::lockfile::UserLock,
) -> DaloResult<()> {
    let written = apply_prepared_target_writes(prepared)?;
    if let Err(error) = store::write_user_lock(paths, lock) {
        return Err(rollback_prepared_target_writes(prepared, &written, error));
    }
    Ok(())
}

fn apply_prepared_target_writes(
    prepared: &mut [PreparedInstructionMutation],
) -> DaloResult<Vec<(usize, TargetIdentity)>> {
    let mut written = Vec::new();
    for (index, mutation) in prepared.iter().enumerate() {
        let Some(rendered) = mutation.rendered.as_deref() else {
            continue;
        };
        match write_target_if_unchanged(&mutation.snapshot, rendered) {
            Ok(identity) => written.push((index, identity)),
            Err(error) => {
                return Err(rollback_prepared_target_writes(prepared, &written, error));
            }
        }
    }
    Ok(written)
}

fn rollback_prepared_target_writes(
    prepared: &[PreparedInstructionMutation],
    written: &[(usize, TargetIdentity)],
    mut error: DaloError,
) -> DaloError {
    for (index, identity) in written.iter().rev() {
        let mutation = &prepared[*index];
        let snapshot = TargetSnapshot {
            target: mutation.snapshot.target.clone(),
            content: mutation.snapshot.content.clone(),
            identity: mutation.snapshot.identity,
        };
        error = restore_target_after_error(
            snapshot,
            mutation
                .rendered
                .as_deref()
                .expect("only rendered mutations are recorded as written"),
            *identity,
            error,
        );
    }
    error
}

/// Active, global, and available instruction packs returned by `instructions list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionPackListReport {
    /// Packs currently rendered into instruction files (preserved from 1.x for JSON compatibility).
    pub active_instruction_packs: Vec<LockedInstructionPack>,
    /// Globally enabled instruction packs from `config.instructions.global` with linked target coverage.
    pub global_packs: Vec<GlobalInstructionPackSummary>,
    /// Explicit file-scoped or target-scoped lock entries not covered by a global pack's native destination.
    pub scoped_bindings: Vec<LockedInstructionPack>,
    /// Available (currently disabled) instruction packs discovered in configured sources.
    pub available_packs: Vec<DiscoveredPack>,
}

/// Delivery summary for one globally enabled instruction pack in `config.instructions.global`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GlobalInstructionPackSummary {
    /// Canonical `<source>:<pack>` reference.
    pub pack_ref: String,
    /// Source ID.
    pub source_id: String,
    /// Pack ID.
    pub pack_id: String,
    /// Linked targets with a verified native global instruction file.
    pub linked_targets: Vec<String>,
    /// Linked targets without a verified native global instruction file.
    pub unsupported_targets: Vec<String>,
    /// De-duplicated physical destinations for linked native targets.
    pub destinations: Vec<PathBuf>,
    /// Count of linked native destinations currently recorded active in `lock.toml`.
    pub delivered_destinations: usize,
}

/// Delivery status of one linked native instruction file for `instructions show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionPackDestinationStatus {
    /// Logical target IDs mapped to this physical destination.
    pub logical_targets: Vec<String>,
    /// Effective physical instruction-file path.
    pub target: PathBuf,
    /// Whether `lock.toml` currently records this pack as active at this path.
    pub active: bool,
}

/// Read-only inspection report for `dalo instructions show <pack>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionPackShowReport {
    /// Canonical `<source>:<pack>` reference.
    pub pack_ref: String,
    /// Source that owns the pack.
    pub source_id: String,
    /// Pack ID.
    pub pack_id: String,
    /// Declared version, when present in frontmatter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Whether the pack is declared globally in `config.instructions.global`.
    pub global: bool,
    /// Rendered Markdown body preview (the content placed inside the managed block).
    pub body: String,
    /// Linked native target destinations that currently hold or would receive this pack.
    pub linked_targets: Vec<InstructionPackDestinationStatus>,
    /// Linked targets without a verified single native global instruction file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_targets: Vec<crate::target::SkippedInstructionTarget>,
    /// Explicit file-scoped or non-linked bindings currently recorded active in `lock.toml`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub explicit_files: Vec<PathBuf>,
}

/// Build the complete read-only `instructions list` report combining global
/// intent (`config.toml`), active lock bindings (`lock.toml`), and available
/// packs discovered across configured sources.
pub fn list_packs(paths: &StorePaths) -> DaloResult<InstructionPackListReport> {
    let config = store::read_config(paths)?;
    let state = store::read_state(paths)?;
    let lock = store::read_user_lock(paths)?;
    let linked = crate::target::resolve_linked_instruction_files(&state.targets)?;

    let mut linked_targets: Vec<String> = linked
        .destinations
        .iter()
        .flat_map(|dest| dest.logical_targets.iter().cloned())
        .collect();
    linked_targets.sort();
    linked_targets.dedup();

    let mut unsupported_targets: Vec<String> = linked
        .skipped_targets
        .iter()
        .map(|skipped| skipped.target_id.clone())
        .collect();
    unsupported_targets.sort();
    unsupported_targets.dedup();

    let mut destinations: Vec<PathBuf> = linked
        .destinations
        .iter()
        .map(|dest| dest.path.clone())
        .collect();
    destinations.sort();

    let global_refs = globally_enabled_pack_refs(&config);
    let mut global_packs = Vec::with_capacity(global_refs.len());
    for pack_ref in &global_refs {
        let Ok((source_id, pack_id)) = parse_pack_selector(pack_ref) else {
            continue;
        };
        let delivered_destinations = destinations
            .iter()
            .filter(|dest| {
                lock.active_instruction_packs.iter().any(|entry| {
                    entry.source_id == source_id
                        && entry.pack_id == pack_id
                        && targets_match(paths, entry, dest)
                })
            })
            .count();
        global_packs.push(GlobalInstructionPackSummary {
            pack_ref: pack_ref.clone(),
            source_id,
            pack_id,
            linked_targets: linked_targets.clone(),
            unsupported_targets: unsupported_targets.clone(),
            destinations: destinations.clone(),
            delivered_destinations,
        });
    }

    let scoped_bindings =
        lock.active_instruction_packs
            .iter()
            .filter(|entry| {
                let entry_ref = format!("{}:{}", entry.source_id, entry.pack_id);
                let is_global_native = global_refs.contains(&entry_ref)
                    && (destinations
                        .iter()
                        .any(|dest| targets_match(paths, entry, dest))
                        || crate::target::is_known_native_instruction_file(
                            &lock_entry_target_path(paths, &entry.target),
                        ));
                !is_global_native
            })
            .cloned()
            .collect();

    let available_packs = discover_packs(paths, &config.sources, &lock.active_instruction_packs)
        .into_iter()
        .filter(|pack| !pack.enabled && !global_refs.contains(&pack.pack_ref()))
        .collect();

    Ok(InstructionPackListReport {
        active_instruction_packs: lock.active_instruction_packs,
        global_packs,
        scoped_bindings,
        available_packs,
    })
}

/// Inspect one instruction pack without acquiring locks or mutating files.
pub fn show_pack(paths: &StorePaths, selector: &str) -> DaloResult<InstructionPackShowReport> {
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    let config = store::read_config(paths)?;
    let pack = if source_id == "local" {
        read_local_pack(paths, &pack_id)?
    } else {
        let source = config
            .sources
            .iter()
            .find(|source| source.id == source_id)
            .ok_or_else(|| {
                DaloError::unknown_source(
                    source_id.clone(),
                    config
                        .sources
                        .iter()
                        .map(|source| source.id.clone())
                        .collect(),
                )
            })?;
        read_source_pack(source, &pack_id)?
    };
    let pack_ref = format!("{source_id}:{pack_id}");
    let global = globally_enabled_pack_refs(&config).contains(&pack_ref);
    let state = store::read_state(paths)?;
    let linked = crate::target::resolve_linked_instruction_files(&state.targets)?;
    let lock = store::read_user_lock(paths).unwrap_or_else(|_| crate::lockfile::UserLock::empty());

    let mut linked_targets = linked
        .destinations
        .iter()
        .map(|dest| {
            let active = lock.active_instruction_packs.iter().any(|entry| {
                entry.source_id == source_id
                    && entry.pack_id == pack_id
                    && targets_match(paths, entry, &dest.path)
            });
            InstructionPackDestinationStatus {
                logical_targets: dest.logical_targets.clone(),
                target: dest.path.clone(),
                active,
            }
        })
        .collect::<Vec<_>>();
    linked_targets.sort_by(|left, right| left.target.cmp(&right.target));

    let explicit_files = lock
        .active_instruction_packs
        .iter()
        .filter(|entry| {
            entry.source_id == source_id
                && entry.pack_id == pack_id
                && !linked
                    .destinations
                    .iter()
                    .any(|dest| targets_match(paths, entry, &dest.path))
        })
        .map(|entry| entry.target.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    Ok(InstructionPackShowReport {
        pack_ref,
        source_id,
        pack_id: pack.id,
        version: pack.version,
        global,
        body: pack.body,
        linked_targets,
        skipped_targets: linked.skipped_targets,
        explicit_files,
    })
}

/// Drift detected for an active instruction pack's rendered block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionBlockDrift {
    /// Source that owns the pack.
    pub source_id: String,
    /// Pack ID.
    pub pack_id: String,
    /// Instruction-file target that should contain the block.
    pub target: PathBuf,
    /// Logical target IDs the block was rendered for; empty for an explicit
    /// file binding.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logical_targets: Vec<String>,
    /// Drift kind.
    pub kind: InstructionBlockDriftKind,
    /// Whether the next `dalo sync` re-renders the block on its own: the pack
    /// changed while the block still matches what Dalo rendered. A stale block
    /// that is not refreshable was edited outside Dalo and stops sync.
    pub refreshable: bool,
    /// Whether the block in the file no longer matches the render hash
    /// recorded in `lock.toml`, so a person edited it. Set for a `stale`
    /// block that is not refreshable, and for a `source_missing` block
    /// edited while its pack cannot be read. Dalo never removes or rewrites
    /// such a block on its own; omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub edited: bool,
    /// Whether the block belongs to a global pack but has no lock entry for
    /// this file, for example after `dalo instructions disable <pack> <file>`
    /// left an edited block in place. Sync renders the pack into the file of
    /// every linked target, and it stops here instead of overwriting text it
    /// cannot prove it rendered; omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub untracked: bool,
    /// Human-readable detail.
    pub message: String,
}

/// An active pack whose rendered block still uses the pre-1.0 rendering.
///
/// Releases before pack metadata was hidden from agents rendered `version:` and
/// `topics:` lines into the managed block. Those blocks are still accepted, and
/// the next `dalo sync` rewrites them, so this is a migration to announce rather
/// than drift to repair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LegacyInstructionBlock {
    /// Source that owns the pack.
    pub source_id: String,
    /// Pack ID.
    pub pack_id: String,
    /// Instruction-file target that contains the block.
    pub target: PathBuf,
}

/// Active packs whose rendered block still uses the pre-1.0 rendering.
#[must_use]
pub fn legacy_instruction_blocks(
    paths: &StorePaths,
    sources: &[SourceConfig],
    active: &[LockedInstructionPack],
) -> Vec<LegacyInstructionBlock> {
    let mut legacy = active
        .iter()
        .filter(|entry| renders_legacy_block(paths, sources, entry))
        .map(|entry| LegacyInstructionBlock {
            source_id: entry.source_id.clone(),
            pack_id: entry.pack_id.clone(),
            target: lock_entry_target_path(paths, &entry.target),
        })
        .collect::<Vec<_>>();
    legacy.sort_by(|left, right| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.pack_id.cmp(&right.pack_id))
    });
    legacy
}

fn renders_legacy_block(
    paths: &StorePaths,
    sources: &[SourceConfig],
    entry: &LockedInstructionPack,
) -> bool {
    let Ok(pack) = read_pack_for_lock_entry(paths, sources, entry) else {
        return false;
    };
    let Ok(content) = read_instruction_file(&lock_entry_target_path(paths, &entry.target)) else {
        return false;
    };
    let marker_id = lock_marker_id(entry);
    let line_ending = line_ending_for(&content);
    let Ok(current) =
        render_pack_managed_block_with_line_ending(&marker_id, &pack.body, line_ending)
    else {
        return false;
    };
    let Ok(legacy) =
        render_legacy_pack_managed_block_with_line_ending(&marker_id, &pack.body, line_ending)
    else {
        return false;
    };
    if current == legacy {
        return false;
    }
    matches!(
        find_block_known(&content, &marker_id, &|block| block == legacy),
        Ok(Some((start, end))) if content[start..end] == legacy
    )
}

/// Instruction block drift classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstructionBlockDriftKind {
    /// The expected managed block is absent.
    Missing,
    /// Markers are malformed, duplicated, or unreadable.
    Malformed,
    /// The block exists but no longer matches the current pack body.
    Stale,
    /// The active lock entry points to a pack that cannot be read.
    SourceMissing,
}

fn start_marker(pack_id: &str) -> String {
    format!("{START_MARKER_PREFIX}{pack_id} -->")
}

fn end_marker(pack_id: &str) -> String {
    format!("{END_MARKER_PREFIX}{pack_id} -->")
}

fn pack_ref(source_id: &str, pack_id: &str) -> String {
    format!("{source_id}:{pack_id}")
}

fn marker_id(source_id: &str, pack_id: &str) -> String {
    if source_id == "local" {
        pack_id.to_owned()
    } else {
        pack_ref(source_id, pack_id)
    }
}

fn lock_marker_id(entry: &LockedInstructionPack) -> String {
    marker_id(&entry.source_id, &entry.pack_id)
}

/// Byte offsets `(start, end)` spanning a pack's managed block, markers included.
fn find_block(content: &str, pack_id: &str) -> DaloResult<Option<(usize, usize)>> {
    find_block_known(content, pack_id, &|_| false)
}

/// Like [`find_block`], but a span `is_known_render` accepts, because it is
/// exactly a block Dalo recorded or would render now, is never refused by
/// the fence heuristic: its boundaries are proven by its content, and the
/// heuristic only guesses where a person moved a marker.
fn find_block_known(
    content: &str,
    pack_id: &str,
    is_known_render: &dyn Fn(&str) -> bool,
) -> DaloResult<Option<(usize, usize)>> {
    let start = start_marker(pack_id);
    let end = end_marker(pack_id);
    let starts = content.match_indices(&start).collect::<Vec<_>>();
    let ends = content.match_indices(&end).collect::<Vec<_>>();

    match (starts.as_slice(), ends.as_slice()) {
        ([], []) => Ok(None),
        ([(start_idx, _)], [(end_idx, _)]) if start_idx < end_idx => {
            let span = (*start_idx, end_idx + end.len());
            // Callers replace or remove everything in the span without
            // comparing it to a rendering, so its boundaries must be beyond
            // doubt: each marker alone on its line, and no other marker text
            // between them. A rendered body never contains marker text.
            if !marker_on_own_line(content, span.0, span.0 + start.len())
                || !marker_on_own_line(content, *end_idx, span.1)
            {
                return Err(DaloError::MalformedInstructionBlock {
                    pack_id: pack_id.to_owned(),
                    reason: "a marker shares its line with other text, so the block's boundaries are ambiguous; put each marker on its own line".to_owned(),
                });
            }
            let inner = &content[span.0 + start.len()..*end_idx];
            if contains_marker_like_text(inner) {
                return Err(DaloError::MalformedInstructionBlock {
                    pack_id: pack_id.to_owned(),
                    reason:
                        "the block contains other Dalo marker text, such as a damaged marker, so its boundaries are ambiguous"
                            .to_owned(),
                });
            }
            if end_marker_is_fenced(inner, &content[span.1..])
                && !is_known_render(&content[span.0..span.1])
            {
                return Err(DaloError::MalformedInstructionBlock {
                    pack_id: pack_id.to_owned(),
                    reason: "the end marker sits inside a fenced code block, so the block's boundaries are ambiguous".to_owned(),
                });
            }
            Ok(Some(span))
        }
        ([], _) => Err(DaloError::MalformedInstructionBlock {
            pack_id: pack_id.to_owned(),
            reason: "end marker exists without a matching start marker".to_owned(),
        }),
        (_, []) => Err(DaloError::MalformedInstructionBlock {
            pack_id: pack_id.to_owned(),
            reason: "start marker exists without a matching end marker".to_owned(),
        }),
        _ => Err(DaloError::MalformedInstructionBlock {
            pack_id: pack_id.to_owned(),
            reason: "expected exactly one ordered start/end marker pair".to_owned(),
        }),
    }
}

/// Why Dalo refuses to remove or rewrite a block it cannot prove it rendered.
const UNOWNED_BLOCK_REASON: &str = "the text between its markers no longer matches what Dalo rendered: it was edited, or a marker was removed so the block now runs into other text, and Dalo removes or rewrites only text it can prove it rendered";

/// Whether a block, markers included, holds exactly what Dalo rendered.
///
/// Markers alone never prove where Dalo's text ends: a person may have
/// edited the block, or deleted its end marker so that the span now runs to
/// a quoted marker further down and takes in their own text. So before a
/// block is removed or rewritten, its text, markers included, is compared
/// with the render hash recorded in `lock.toml` for any of `entries`; the
/// hash treats CRLF and LF line endings alike, and nothing else. A block
/// without a matching hash still counts as Dalo's when it equals what the
/// pack renders now, current or legacy rendering, because removing it then
/// loses nothing a person wrote. Whether the pack can be read only matters
/// for that second check.
fn block_text_is_dalo_rendered(
    paths: &StorePaths,
    selector: &str,
    entries: &[&LockedInstructionPack],
    block: &str,
    line_ending: &str,
) -> bool {
    let hash = block_sha256(block);
    if entries
        .iter()
        .any(|entry| entry.rendered_block_hash.as_deref() == Some(hash.as_str()))
    {
        return true;
    }
    let Ok((source_id, pack_id)) = parse_pack_selector(selector) else {
        return false;
    };
    let marker = marker_id(&source_id, &pack_id);
    let renders = |body: &str| {
        render_pack_managed_block_with_line_ending(&marker, body, line_ending)
            .is_ok_and(|expected| expected == block)
            || render_legacy_pack_managed_block_with_line_ending(&marker, body, line_ending)
                .is_ok_and(|legacy| legacy == block)
    };
    if entries.is_empty() {
        return resolve_pack(paths, selector).is_ok_and(|resolved| renders(&resolved.pack.body));
    }
    let sources = store::read_config(paths)
        .map(|config| config.sources)
        .unwrap_or_default();
    entries.iter().any(|entry| {
        read_pack_for_lock_entry(paths, &sources, entry).is_ok_and(|pack| renders(&pack.body))
    })
}

/// The refusal for a block [`block_text_is_dalo_rendered`] does not accept.
fn unowned_block(pack_id: &str) -> DaloError {
    DaloError::MalformedInstructionBlock {
        pack_id: pack_id.to_owned(),
        reason: UNOWNED_BLOCK_REASON.to_owned(),
    }
}

/// Whether `text` holds anything that looks like a Dalo marker, intact or
/// damaged, in any letter case: an HTML comment opener followed by the word
/// `dalo`, or `dalo:` followed by the whole word `start`, `begin`, or `end`,
/// or a truncation of one of them at least two letters long, and then by
/// whitespace, `-->`, or the end of the text.
///
/// A rendered body never contains such text, so finding it inside a candidate
/// block means a person edited the markers and the boundaries are in doubt.
/// This is only a cheap extra check: what proves a block is Dalo's is its
/// render hash, see [`block_text_is_dalo_rendered`]. So it stays narrow enough to
/// let prose such as `dalo:starter-kit` or `dalo:endpoints` through.
fn contains_marker_like_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let comment_opener = lower.match_indices("<!--").any(|(index, opener)| {
        lower[index + opener.len()..]
            .trim_start()
            .strip_prefix("dalo")
            .is_some_and(|rest| {
                !rest
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_alphanumeric() || character == '_')
            })
    });
    let marker_word = lower.match_indices("dalo:").any(|(index, prefix)| {
        let rest = &lower[index + prefix.len()..];
        let word_len = rest
            .find(|character: char| !character.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(word_len);
        let ends_marker_word =
            after.is_empty() || after.starts_with("-->") || after.starts_with(char::is_whitespace);
        word.len() >= 2
            && ends_marker_word
            && ["start", "begin", "end"]
                .iter()
                .any(|keyword| keyword.starts_with(word))
    });
    comment_opener || marker_word
}

/// The fence character and length of the code fence `line` opens.
#[cfg(test)]
fn code_fence(line: &str) -> Option<(char, usize)> {
    fence_opener(line).map(|fence| (fence.character, fence.length))
}

/// An opening code fence and the column its first fence character sits at.
#[derive(Clone, Copy)]
struct Fence {
    character: char,
    length: usize,
    column: usize,
}

/// The code fence `line` opens: up to three spaces of indentation, then at
/// least three backticks or tildes. A fence may follow list item and block
/// quote markers, as in ```` - ```sh ````.
///
/// As in CommonMark, the info string after a backtick fence may not contain
/// a backtick, so a line such as ```` ```code``` ```` is an inline code span,
/// not a fence.
fn fence_opener(line: &str) -> Option<Fence> {
    let rest = strip_container_markers(line, true);
    let indent = rest.len() - rest.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let fence = &rest[indent..];
    let character = fence.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = fence.chars().take_while(|c| *c == character).count();
    if character == '`' && fence[length..].contains('`') {
        return None;
    }
    (length >= 3).then_some(Fence {
        character,
        length,
        column: line.len() - fence.len(),
    })
}

/// Strips the block quote markers (`>`) and, with `lists`, the list item
/// markers (`-`, `+`, `*`, `1.` or `1)` followed by a space) that start
/// `line`, each with up to three spaces before it.
fn strip_container_markers(line: &str, lists: bool) -> &str {
    let mut rest = line;
    loop {
        let indent = rest.len() - rest.trim_start_matches(' ').len();
        if indent > 3 {
            return rest;
        }
        let after = &rest[indent..];
        if let Some(quoted) = after.strip_prefix('>') {
            rest = quoted.strip_prefix(' ').unwrap_or(quoted);
            continue;
        }
        if !lists {
            return rest;
        }
        let digits = after.chars().take_while(char::is_ascii_digit).count();
        let marker_len = if after.starts_with(['-', '+', '*']) {
            1
        } else if (1..=9).contains(&digits) && after[digits..].starts_with(['.', ')']) {
            digits + 1
        } else {
            0
        };
        match after.get(marker_len..) {
            Some(item) if marker_len > 0 && item.starts_with([' ', '\t']) => rest = &item[1..],
            _ => return rest,
        }
    }
}

/// Whether `line` closes the code fence `open`: the same character, at
/// least as long, and nothing else on the line. A closing fence inside a
/// list item is indented like the item's content, so it may sit up to three
/// columns past where the opening fence started.
fn closes_fence(line: &str, open: Fence) -> bool {
    let rest = strip_container_markers(line, false);
    let indent = rest.len() - rest.trim_start_matches(' ').len();
    if indent > open.column + 3 {
        return false;
    }
    let fence = &rest[indent..];
    let length = fence.chars().take_while(|c| *c == open.character).count();
    length >= 3 && length >= open.length && fence[length..].trim().is_empty()
}

/// Whether the end marker that follows `inner` sits inside a fenced code
/// block: a fence opened within the block is still open at the end marker and
/// is closed by a fence after it.
///
/// A fence that never closes is left alone, so a pack whose body ends inside an
/// unclosed fence still renders and is found again.
fn end_marker_is_fenced(inner: &str, after: &str) -> bool {
    let mut open: Option<Fence> = None;
    for line in inner.lines() {
        match open {
            None => open = fence_opener(line),
            Some(fence) if closes_fence(line, fence) => open = None,
            Some(_) => {}
        }
    }
    open.is_some_and(|fence| after.lines().skip(1).any(|line| closes_fence(line, fence)))
}

/// Whether `content[start..end]` is alone on its line, apart from spaces
/// and tabs.
fn marker_on_own_line(content: &str, start: usize, end: usize) -> bool {
    let line_start = content[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = content[end..]
        .find('\n')
        .map_or(content.len(), |index| end + index);
    let blank = |text: &str| {
        text.chars()
            .all(|character| matches!(character, ' ' | '\t' | '\r'))
    };
    blank(&content[line_start..start]) && blank(&content[end..line_end])
}

/// Render `body` into `content` as `pack_id`'s managed block.
///
/// When the block exists, only the bytes between its markers change. When it does
/// not, the block is appended, separated from existing content by a blank line.
/// Rendering the same body twice is idempotent.
pub fn render_block(content: &str, pack_id: &str, body: &str) -> DaloResult<String> {
    render_block_known(content, pack_id, body, &|_| false)
}

/// [`render_block`] over an existing block `is_known_render` accepts, see
/// [`find_block_known`]. A block that already equals the rendering is
/// always accepted, so rendering stays idempotent.
fn render_block_known(
    content: &str,
    pack_id: &str,
    body: &str,
    is_known_render: &dyn Fn(&str) -> bool,
) -> DaloResult<String> {
    let line_ending = line_ending_for(content);
    let block = render_managed_block_with_line_ending(pack_id, body, line_ending)?;
    let known = |existing: &str| existing == block || is_known_render(existing);
    Ok(match find_block_known(content, pack_id, &known)? {
        Some((start_idx, end_idx)) => {
            format!("{}{}{}", &content[..start_idx], block, &content[end_idx..])
        }
        None => append_block(content, &block, line_ending),
    })
}

/// Render an instruction pack after removing metadata consumed by Dalo itself.
///
/// The source body remains intact for locks, discovery, and overlap detection;
/// only the managed block omits recognized metadata lines from agent-visible
/// content.
fn render_pack_block(content: &str, pack_id: &str, source_body: &str) -> DaloResult<String> {
    render_pack_block_known(content, pack_id, source_body, &|_| false)
}

/// [`render_pack_block`] over an existing block `is_known_render` accepts.
fn render_pack_block_known(
    content: &str,
    pack_id: &str,
    source_body: &str,
    is_known_render: &dyn Fn(&str) -> bool,
) -> DaloResult<String> {
    render_block_known(
        content,
        pack_id,
        &strip_recognized_pack_metadata(source_body),
        is_known_render,
    )
}

/// [`render_pack_block`] for `enable`: a block whose bytes match the render
/// hash recorded by the matching lock entry is Dalo's own, unchanged render
/// and is replaced even where the fence heuristic would call its span
/// ambiguous. Sync and status accept it the same way.
#[allow(clippy::too_many_arguments)]
fn render_pack_block_for_enable(
    paths: &StorePaths,
    named_file: bool,
    lock: &crate::lockfile::UserLock,
    source_id: &str,
    pack_id: &str,
    target: &Path,
    content: &str,
    marker_id: &str,
    source_body: &str,
) -> DaloResult<String> {
    let named = named_file_matcher(paths, &lock.active_instruction_packs, target);
    let matches = |entry: &LockedInstructionPack| {
        if named_file {
            named(entry)
        } else {
            targets_match(paths, entry, target)
        }
    };
    let recorded_hashes = lock
        .active_instruction_packs
        .iter()
        .filter(|entry| entry.source_id == source_id && entry.pack_id == pack_id && matches(entry))
        .filter_map(|entry| entry.rendered_block_hash.clone())
        .collect::<Vec<_>>();
    let is_known_render =
        |block: &str| !recorded_hashes.is_empty() && recorded_hashes.contains(&block_sha256(block));
    render_pack_block_known(content, marker_id, source_body, &is_known_render)
}

#[cfg(test)]
fn render_managed_block(pack_id: &str, body: &str) -> DaloResult<String> {
    render_managed_block_with_line_ending(pack_id, body, "\n")
}

fn render_managed_block_with_line_ending(
    pack_id: &str,
    body: &str,
    line_ending: &str,
) -> DaloResult<String> {
    validate_body_markers(pack_id, body)?;
    let body = normalize_line_endings(
        body.trim_matches(|character| character == '\n' || character == '\r'),
        line_ending,
    );
    Ok(format!(
        "{}{}{}{}{}",
        start_marker(pack_id),
        line_ending,
        body,
        line_ending,
        end_marker(pack_id)
    ))
}

fn render_pack_managed_block_with_line_ending(
    pack_id: &str,
    source_body: &str,
    line_ending: &str,
) -> DaloResult<String> {
    render_managed_block_with_line_ending(
        pack_id,
        &strip_recognized_pack_metadata(source_body),
        line_ending,
    )
}

/// Render the raw source body used by Dalo releases before pack metadata was
/// omitted from agent-visible managed blocks.
fn render_legacy_pack_managed_block_with_line_ending(
    pack_id: &str,
    source_body: &str,
    line_ending: &str,
) -> DaloResult<String> {
    render_managed_block_with_line_ending(pack_id, source_body, line_ending)
}

fn validate_body_markers(pack_id: &str, body: &str) -> DaloResult<()> {
    if contains_marker_like_text(body) {
        return Err(DaloError::MalformedInstructionBlock {
            pack_id: pack_id.to_owned(),
            reason: "instruction pack body contains dalo managed-block marker text".to_owned(),
        });
    }

    Ok(())
}

/// Check active instruction-pack lock entries against their rendered target blocks.
#[must_use]
pub fn instruction_block_drifts(
    paths: &StorePaths,
    sources: &[SourceConfig],
    active: &[LockedInstructionPack],
) -> Vec<InstructionBlockDrift> {
    let mut drifts = Vec::new();
    for entry in active {
        if let Some(drift) = instruction_block_drift(paths, sources, entry) {
            drifts.push(drift);
        }
    }
    drifts.sort_by(|left, right| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.pack_id.cmp(&right.pack_id))
    });
    drifts
}

pub(crate) fn instruction_block_drift(
    paths: &StorePaths,
    sources: &[SourceConfig],
    entry: &LockedInstructionPack,
) -> Option<InstructionBlockDrift> {
    let drift = |kind, message: String| InstructionBlockDrift {
        source_id: entry.source_id.clone(),
        pack_id: entry.pack_id.clone(),
        target: entry.target.clone(),
        logical_targets: entry.logical_targets.clone(),
        kind,
        refreshable: false,
        edited: false,
        untracked: false,
        message,
    };
    let target = lock_entry_target_path(paths, &entry.target);
    let marker_id = lock_marker_id(entry);
    let matches_recorded_render = |block: &str| {
        entry
            .rendered_block_hash
            .as_ref()
            .is_some_and(|hash| *hash == block_sha256(block))
    };
    // An edit is found by the recorded render hash alone, so it is reported
    // even while the pack cannot be read or rendered.
    let edited_by_hash = |content: &str| {
        matches!(
            find_block_known(content, &marker_id, &matches_recorded_render),
            Ok(Some((start, end))) if !matches_recorded_render(&content[start..end])
        )
    };
    let pack = match read_pack_for_lock_entry(paths, sources, entry) {
        Ok(pack) => pack,
        Err(error) => {
            let edited =
                read_instruction_file(&target).is_ok_and(|content| edited_by_hash(&content));
            return Some(InstructionBlockDrift {
                edited,
                ..drift(
                    InstructionBlockDriftKind::SourceMissing,
                    format!("active instruction pack source could not be read: {error}"),
                )
            });
        }
    };
    let content = match read_instruction_file(&target) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Some(drift(
                InstructionBlockDriftKind::Missing,
                "instruction target file is missing".to_owned(),
            ));
        }
        Err(error) => {
            return Some(drift(
                InstructionBlockDriftKind::Malformed,
                format!("instruction target file could not be read: {error}"),
            ));
        }
    };
    let line_ending = line_ending_for(&content);
    let rendered = render_pack_managed_block_with_line_ending(&marker_id, &pack.body, line_ending)
        .and_then(|expected| {
            render_legacy_pack_managed_block_with_line_ending(&marker_id, &pack.body, line_ending)
                .map(|legacy| (expected, legacy))
        });
    let (expected, legacy_expected) = match rendered {
        Ok(blocks) => blocks,
        Err(error) => {
            return Some(InstructionBlockDrift {
                edited: edited_by_hash(&content),
                ..drift(
                    InstructionBlockDriftKind::SourceMissing,
                    format!("active instruction pack body is invalid: {error}"),
                )
            });
        }
    };
    let is_known_render = |block: &str| {
        block == expected || block == legacy_expected || matches_recorded_render(block)
    };
    match find_block_known(&content, &marker_id, &is_known_render) {
        Ok(Some((start_idx, end_idx)))
            if content[start_idx..end_idx] == expected
                || content[start_idx..end_idx] == legacy_expected =>
        {
            None
        }
        Ok(Some((start_idx, end_idx))) => {
            // Only a local pack can change under a block Dalo rendered: a
            // source pack is read at its recorded commit. A block that still
            // matches the recorded rendering is refreshed by the next sync;
            // anything else was edited in the instruction file.
            let unedited = matches_recorded_render(&content[start_idx..end_idx]);
            let refreshable = entry.source_id == "local" && unedited;
            let message = if refreshable {
                "instruction pack changed since the block was rendered; the next sync refreshes it"
            } else {
                "instruction block was edited outside Dalo and no longer matches the pack"
            };
            Some(InstructionBlockDrift {
                refreshable,
                edited: !refreshable,
                ..drift(InstructionBlockDriftKind::Stale, message.to_owned())
            })
        }
        Ok(None) => Some(drift(
            InstructionBlockDriftKind::Missing,
            "instruction block is missing from target file".to_owned(),
        )),
        Err(error) => Some(drift(
            InstructionBlockDriftKind::Malformed,
            error.to_string(),
        )),
    }
}

/// How a person resolves one instruction block drift.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionDriftRecovery {
    /// What is wrong, phrased for `status` after the pack and file.
    pub problem: String,
    /// Whether `dalo sync` stops on this drift until it is resolved.
    pub blocks_sync: bool,
    /// A command that resolves the drift without discarding anything the
    /// person wrote, when one exists. Doctor offers it as `next`.
    pub command: Option<String>,
    /// Labeled ways out, each with a command or a manual step.
    pub options: Vec<String>,
}

/// Recovery guidance for one drifted block.
///
/// Commands are unscoped `dalo ...` strings, always source-qualified;
/// callers add the store or project scope. Commands that restore or
/// discard a block name its file, so they touch only that block and keep
/// the binding's logical targets: a pack-wide command would re-render the
/// pack's other files too and overwrite edits there. Removing a global pack
/// (declared in `config.instructions.global`) uses the command without a
/// file, because the next sync would restore a file-specific removal.
///
/// `orphan` is the orphaned block the drift belongs to, if any: sync no
/// longer refreshes such a block, so its drift never stops a sync and its
/// recovery is [`orphaned_block_recovery`].
///
/// `all_drifts` is every drift found: removing a global pack everywhere
/// also deletes edited blocks of the pack in other files, so that option
/// names them.
#[must_use]
pub fn instruction_drift_recovery(
    paths: &StorePaths,
    drift: &InstructionBlockDrift,
    all_drifts: &[InstructionBlockDrift],
    global_refs: &BTreeSet<String>,
    orphan: Option<&OrphanedInstructionBlock>,
) -> InstructionDriftRecovery {
    if let Some(orphan) = orphan {
        return orphaned_block_recovery(paths, orphan);
    }
    let pack = pack_ref(&drift.source_id, &drift.pack_id);
    let file = lock_entry_target_path(paths, &drift.target);
    if drift.untracked && drift.kind == InstructionBlockDriftKind::Stale {
        return InstructionDriftRecovery {
            problem: "edited block of a global pack has no lock entry, which stops the next sync"
                .to_owned(),
            blocks_sync: true,
            command: None,
            options: untracked_block_options(paths, &drift.source_id, &drift.pack_id, &file),
        };
    }
    let quoted_file = crate::error::shell_quote_argument(&file.to_string_lossy());
    let global = !drift.logical_targets.is_empty() && global_refs.contains(&pack);
    let disable_scope = if global {
        String::new()
    } else if drift.logical_targets.is_empty() {
        format!(" {quoted_file}")
    } else {
        drift
            .logical_targets
            .iter()
            .map(|target| format!(" --target {}", crate::error::shell_quote_argument(target)))
            .collect()
    };
    let dalo = |arguments: &str| store::dalo_command(&paths.root, arguments);
    let enable_file = dalo(&format!("instructions enable {pack} {quoted_file}"));
    let disable = dalo(&format!("instructions disable {pack}{disable_scope}"));
    // The edited blocks the disable command reaches. It leaves each of them
    // as it is, edits included, and only stops tracking it, so the option
    // says so instead of promising to remove the pack.
    let mut edited_files = all_drifts
        .iter()
        .filter(|other| {
            other.source_id == drift.source_id
                && other.pack_id == drift.pack_id
                && other.edited
                && (global
                    || other.target == drift.target
                    || other
                        .logical_targets
                        .iter()
                        .any(|target| drift.logical_targets.contains(target)))
        })
        .map(|other| {
            crate::error::shell_quote_argument(
                &lock_entry_target_path(paths, &other.target).to_string_lossy(),
            )
        })
        .collect::<Vec<_>>();
    edited_files.sort();
    edited_files.dedup();
    let remove = if global {
        "or remove the pack everywhere"
    } else {
        "or remove the pack"
    };
    let disable_label = if edited_files.is_empty() {
        remove.to_owned()
    } else {
        format!(
            "{remove}; the edited block in {} stays in place, edits included, and is no longer tracked, so delete it by hand if you want it gone",
            edited_files.join(", ")
        )
    };
    let sync = dalo("sync");
    match drift.kind {
        InstructionBlockDriftKind::Stale if drift.refreshable => InstructionDriftRecovery {
            problem: "the pack changed; waiting for sync".to_owned(),
            blocks_sync: false,
            command: Some(sync.clone()),
            options: vec![format!("run: {sync}")],
        },
        InstructionBlockDriftKind::Stale => {
            match edited_block_keep_option(paths, &drift.source_id, &drift.pack_id, &file) {
                KeepEditedBlock::CopyIntoLocalPack(pack_file) => InstructionDriftRecovery {
                    problem: "block edited outside Dalo, which stops the next sync".to_owned(),
                    blocks_sync: true,
                    command: None,
                    options: vec![
                        format!(
                            "keep the edit: copy it into {}, then run: {sync}",
                            crate::error::shell_quote_argument(&pack_file.to_string_lossy())
                        ),
                        format!("discard the edit in this file only: {enable_file}"),
                    ],
                },
                KeepEditedBlock::Adopt => {
                    let adopt = dalo(&format!("instructions adopt {pack} {quoted_file}"));
                    InstructionDriftRecovery {
                        problem: "block edited outside Dalo, which stops the next sync".to_owned(),
                        blocks_sync: true,
                        command: Some(adopt.clone()),
                        options: vec![
                            format!("keep the edit as a local pack: {adopt}"),
                            format!("discard the edit in this file only: {enable_file}"),
                        ],
                    }
                }
                KeepEditedBlock::CopyOut(reason) => InstructionDriftRecovery {
                    problem: "block edited outside Dalo, which stops the next sync".to_owned(),
                    blocks_sync: true,
                    command: None,
                    options: vec![
                        format!(
                            "keep the edit: adoption is unavailable ({reason}); copy the edited text out of {quoted_file} into a pack of your own, then discard it here"
                        ),
                        format!("discard the edit in this file only: {enable_file}"),
                    ],
                },
            }
        }
        InstructionBlockDriftKind::Missing => InstructionDriftRecovery {
            problem: "managed block is missing, which stops the next sync".to_owned(),
            blocks_sync: true,
            command: Some(enable_file.clone()),
            options: vec![
                format!("restore it in this file: {enable_file}"),
                format!("{disable_label}: {disable}"),
            ],
        },
        // No command can tell where a block with damaged or ambiguous
        // markers ends, so only a manual repair is offered.
        InstructionBlockDriftKind::Malformed => InstructionDriftRecovery {
            problem: "managed block markers are damaged or ambiguous, which stops the next sync"
                .to_owned(),
            blocks_sync: true,
            command: None,
            options: vec![format!(
                "repair by hand: fix the Dalo markers in {quoted_file} so each sits alone on its own line with nothing but the block between them, then run: {sync}"
            )],
        },
        InstructionBlockDriftKind::SourceMissing => InstructionDriftRecovery {
            problem: "the pack cannot be read".to_owned(),
            blocks_sync: true,
            command: None,
            options: vec![
                format!("restore the pack file or its source, then run: {sync}"),
                format!("{disable_label}: {disable}"),
            ],
        },
    }
}

/// Ways out for an edited block of a global pack that no lock entry tracks,
/// such as the block `dalo instructions disable <pack> <file>` leaves in
/// place when it was edited. Sync renders the pack into that file again and
/// stops on the edit until one of these resolves it.
#[must_use]
pub fn untracked_block_options(
    paths: &StorePaths,
    source_id: &str,
    pack_id: &str,
    file: &Path,
) -> Vec<String> {
    let pack = pack_ref(source_id, pack_id);
    let quoted_file = crate::error::shell_quote_argument(&file.to_string_lossy());
    let dalo = |arguments: &str| store::dalo_command(&paths.root, arguments);
    let sync = dalo("sync");
    let keep = if source_id == "local" {
        let pack_file = paths.local_instructions_dir.join(format!("{pack_id}.md"));
        format!(
            "keep the edit: copy it into {}, then run: {sync}",
            crate::error::shell_quote_argument(&pack_file.to_string_lossy())
        )
    } else {
        format!(
            "keep the edit: copy the edited text out of {quoted_file} into a pack of your own, then discard it here"
        )
    };
    vec![
        keep,
        format!(
            "discard the edit in this file only: {}",
            dalo(&format!("instructions enable {pack} {quoted_file}"))
        ),
        format!(
            "remove the block by hand: delete it from {quoted_file}, then run: {sync}, which renders the pack there again"
        ),
        format!(
            "stop delivering the pack everywhere: {}; the edited block stays in {quoted_file}, untracked",
            dalo(&format!("instructions disable {pack}"))
        ),
    ]
}

/// How a person keeps an edit made inside a managed block.
pub(crate) enum KeepEditedBlock {
    /// A local pack: copy the edit into its pack file.
    CopyIntoLocalPack(PathBuf),
    /// A source pack that `dalo instructions adopt` accepts for this file.
    Adopt,
    /// A source pack that `adopt` refuses, with its reason: the edit can
    /// only be copied out by hand.
    CopyOut(String),
}

/// Offer adoption only when a dry-run `adopt` accepts it; it refuses, for
/// example, when the local pack already exists or the source moved on.
pub(crate) fn edited_block_keep_option(
    paths: &StorePaths,
    source_id: &str,
    pack_id: &str,
    file: &Path,
) -> KeepEditedBlock {
    if source_id == "local" {
        return KeepEditedBlock::CopyIntoLocalPack(
            paths.local_instructions_dir.join(format!("{pack_id}.md")),
        );
    }
    match adopt_pack(paths, &pack_ref(source_id, pack_id), Some(file), true) {
        Ok(_) => KeepEditedBlock::Adopt,
        Err(DaloError::StateError { reason }) => KeepEditedBlock::CopyOut(reason),
        Err(other) => KeepEditedBlock::CopyOut(other.to_string()),
    }
}

pub(crate) fn lock_entry_target_path(paths: &StorePaths, target: &Path) -> PathBuf {
    if target.is_absolute() {
        target.to_path_buf()
    } else {
        lexically_normalize(&paths.root.join(target))
    }
}

fn read_pack_for_lock_entry(
    paths: &StorePaths,
    sources: &[SourceConfig],
    entry: &LockedInstructionPack,
) -> DaloResult<InstructionPack> {
    if entry.source_id == "local" {
        return read_local_pack(paths, &entry.pack_id);
    }

    let Some(source) = sources.iter().find(|source| source.id == entry.source_id) else {
        return Err(DaloError::unknown_source(
            entry.source_id.clone(),
            sources.iter().map(|source| source.id.clone()).collect(),
        ));
    };
    if !source.enabled {
        return Err(DaloError::StateError {
            reason: format!("instruction pack source `{}` is disabled", source.id),
        });
    }
    validate_source_pack(paths, source, &entry.pack_id, entry.commit.as_deref())?;
    read_source_pack(source, &entry.pack_id)
}

fn append_block(content: &str, block: &str, line_ending: &str) -> String {
    if content.is_empty() {
        return format!("{block}{line_ending}");
    }
    // Normalize the seam to exactly one blank line before the appended block.
    let double_line_ending = format!("{line_ending}{line_ending}");
    let separator = if content.ends_with(&double_line_ending) {
        ""
    } else if content.ends_with(line_ending) {
        line_ending
    } else {
        return format!("{content}{line_ending}{line_ending}{block}{line_ending}");
    };
    format!("{content}{separator}{block}{line_ending}")
}

/// Remove `pack_id`'s managed block, preserving content outside it. The
/// separating blank line added by `append_block` is mirrored back out so
/// `enable` followed by `disable` round-trips byte-identically.
pub fn remove_block(content: &str, pack_id: &str) -> DaloResult<String> {
    remove_block_known(content, pack_id, &|_| false)
}

/// [`remove_block`] of a block `is_known_render` accepts, see
/// [`find_block_known`].
fn remove_block_known(
    content: &str,
    pack_id: &str,
    is_known_render: &dyn Fn(&str) -> bool,
) -> DaloResult<String> {
    let Some((start_idx, end_idx)) = find_block_known(content, pack_id, is_known_render)? else {
        return Ok(content.to_owned());
    };
    let line_ending = line_ending_for(content);
    let before_raw = &content[..start_idx];
    let (before, before_had_line_ending) = strip_line_ending_suffix(before_raw, line_ending);
    let after_raw = &content[end_idx..];
    let (after, _) = strip_line_ending_prefix(after_raw, line_ending);
    Ok(match (before.is_empty(), after.is_empty()) {
        (true, true) => String::new(),
        (true, false) => {
            let (after_trimmed, _) = strip_line_ending_prefix(after, line_ending);
            after_trimmed.to_owned()
        }
        (false, true) => {
            if before_had_line_ending {
                if before.ends_with(line_ending) {
                    before.to_owned()
                } else {
                    format!("{before}{line_ending}")
                }
            } else {
                before.to_owned()
            }
        }
        (false, false) if before.ends_with(line_ending) || after.starts_with(line_ending) => {
            format!("{before}{after}")
        }
        (false, false) => format!("{before}{line_ending}{after}"),
    })
}

fn block_sha256(block: &str) -> String {
    use sha2::{Digest, Sha256};

    let normalized = block.replace("\r\n", "\n");
    Sha256::digest(normalized.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn line_ending_for(content: &str) -> &'static str {
    let crlf_count = content.match_indices("\r\n").count();
    let bytes = content.as_bytes();
    let lf_count = bytes
        .iter()
        .enumerate()
        .filter(|(index, byte)| {
            **byte == b'\n' && (*index == 0 || bytes[index.saturating_sub(1)] != b'\r')
        })
        .count();
    if crlf_count > lf_count { "\r\n" } else { "\n" }
}

fn normalize_line_endings(content: &str, line_ending: &str) -> String {
    content
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', line_ending)
}

fn strip_line_ending_suffix<'a>(content: &'a str, line_ending: &str) -> (&'a str, bool) {
    if let Some(stripped) = content.strip_suffix(line_ending) {
        return (stripped, true);
    }
    if line_ending != "\r\n"
        && let Some(stripped) = content.strip_suffix("\r\n")
    {
        return (stripped, true);
    }
    if let Some(stripped) = content.strip_suffix('\n') {
        return (stripped, true);
    }
    (content, false)
}

fn strip_line_ending_prefix<'a>(content: &'a str, line_ending: &str) -> (&'a str, bool) {
    if let Some(stripped) = content.strip_prefix(line_ending) {
        return (stripped, true);
    }
    if line_ending != "\r\n"
        && let Some(stripped) = content.strip_prefix("\r\n")
    {
        return (stripped, true);
    }
    if let Some(stripped) = content.strip_prefix('\n') {
        return (stripped, true);
    }
    (content, false)
}

/// Whether `content` contains `pack_id`'s managed block.
#[must_use]
pub fn has_block(content: &str, pack_id: &str) -> bool {
    find_block(content, pack_id).is_ok_and(|block| block.is_some())
}

/// Validate a pack ID (same character rules as a source ID).
fn is_valid_pack_id(pack_id: &str) -> bool {
    !pack_id.is_empty()
        && pack_id != "."
        && pack_id != ".."
        && pack_id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

/// Optional `version:` line in the pack's leading lines.
fn parse_version(body: &str) -> Option<String> {
    body.lines()
        .take(5)
        .find_map(|line| line.trim().strip_prefix("version:"))
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Remove the leading metadata lines Dalo recognizes from agent-visible output.
///
/// Metadata is recognized by the same bounded scans as `parse_version` and
/// `parse_topics`. Source line endings and all other content stay unchanged.
fn strip_recognized_pack_metadata(body: &str) -> String {
    let version_line = body.lines().take(5).position(|line| {
        line.trim()
            .strip_prefix("version:")
            .is_some_and(|value| !value.trim().is_empty())
    });
    let topics_line = body.lines().take(8).position(|line| {
        let trimmed = line.trim();
        trimmed.strip_prefix("topics:").is_some() || trimmed.strip_prefix("tags:").is_some()
    });

    body.split_inclusive('\n')
        .enumerate()
        .filter(|(index, _)| Some(*index) != version_line && Some(*index) != topics_line)
        .map(|(_, line)| line)
        .collect()
}

/// Name the one source-qualified pack an unqualified `selector` probably
/// meant when it matched no local pack.
///
/// An unqualified pack ID means `local:<id>`. When exactly one other source
/// offers a pack with that ID, the not-found error suggests its qualified
/// reference; any other error is returned unchanged.
#[must_use]
pub fn suggest_qualified_pack(paths: &StorePaths, selector: &str, error: DaloError) -> DaloError {
    let DaloError::InstructionPackNotFound {
        pack_id,
        path,
        suggestion: None,
    } = error
    else {
        return error;
    };
    let suggestion = if selector.contains(':') {
        None
    } else {
        store::read_config(paths).ok().and_then(|config| {
            let mut matches = discover_packs(paths, &config.sources, &[])
                .into_iter()
                .filter(|pack| pack.source_id != "local" && pack.id == pack_id)
                .map(|pack| pack.pack_ref());
            match (matches.next(), matches.next()) {
                (Some(pack_ref), None) => Some(pack_ref),
                _ => None,
            }
        })
    };
    DaloError::InstructionPackNotFound {
        pack_id,
        path,
        suggestion,
    }
}

/// Read a user-authored pack from `local/instructions/<id>.md`.
pub fn read_local_pack(paths: &StorePaths, pack_id: &str) -> DaloResult<InstructionPack> {
    if !is_valid_pack_id(pack_id) {
        return Err(DaloError::InvalidSourceId {
            id: pack_id.to_owned(),
            reason: "instruction pack id must be `[A-Za-z0-9._-]` and not `.`/`..`".to_owned(),
        });
    }
    read_pack_from_dir(&paths.local_instructions_dir, pack_id)
}

#[derive(Debug, Clone)]
struct ResolvedInstructionPack {
    pack: InstructionPack,
    source_id: String,
    commit: Option<String>,
}

fn parse_pack_selector(selector: &str) -> DaloResult<(String, String)> {
    let (source_id, pack_id) = selector
        .split_once(':')
        .map_or(("local", selector), |(source_id, pack_id)| {
            (source_id, pack_id)
        });
    if source_id.is_empty() || !is_valid_pack_id(pack_id) {
        return Err(DaloError::InvalidArgument {
            reason: "instruction pack references must use `<source>:<pack>` or a local `<pack>`; pack IDs must match `[A-Za-z0-9._-]` and not be `.`/`..`"
                .to_owned(),
        });
    }
    Ok((source_id.to_owned(), pack_id.to_owned()))
}

pub(crate) fn validate_global_pack(paths: &StorePaths, selector: &str) -> DaloResult<()> {
    resolve_pack(paths, selector).map(|_| ())
}

fn resolve_pack(paths: &StorePaths, selector: &str) -> DaloResult<ResolvedInstructionPack> {
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    if source_id == "local" {
        return Ok(ResolvedInstructionPack {
            pack: read_local_pack(paths, &pack_id)?,
            source_id,
            commit: None,
        });
    }

    let config = store::read_config(paths)?;
    let source = config
        .sources
        .iter()
        .find(|source| source.id == source_id)
        .ok_or_else(|| {
            DaloError::unknown_source(
                source_id.clone(),
                config
                    .sources
                    .iter()
                    .map(|source| source.id.clone())
                    .collect(),
            )
        })?;
    if !source.enabled {
        return Err(DaloError::StateError {
            reason: format!(
                "instruction pack source `{source_id}` is disabled; enable the source before activating `{selector}`"
            ),
        });
    }
    let approvals = store::read_approvals(paths)?;
    ensure_instruction_source_approved(paths, source, &approvals.approvals, Some(&pack_id))?;
    let commit = validate_source_pack(paths, source, &pack_id, None)?;
    Ok(ResolvedInstructionPack {
        pack: read_source_pack(source, &pack_id)?,
        source_id,
        commit: Some(commit),
    })
}

fn ensure_instruction_source_approved(
    paths: &StorePaths,
    source: &SourceConfig,
    approvals: &[ApprovalRecord],
    pack_id: Option<&str>,
) -> DaloResult<()> {
    // A project declaration approves skills only. Source trust in a project
    // store never approves an instruction pack; it needs an explicit source
    // approval like any other untrusted source.
    let trusted = source.trusted && !crate::project::is_project_store(&paths.root);
    if trusted
        || approvals
            .iter()
            .any(|approval| approval.scope == "source" && approval.value == source.id)
    {
        return Ok(());
    }
    let subject = pack_id.map_or_else(
        || format!("source `{}`", source.id),
        |pack_id| format!("instruction pack `{}`", pack_ref(&source.id, pack_id)),
    );
    Err(DaloError::StateError {
        reason: format!(
            "approval for {subject} is missing or was revoked; review the source and run `dalo approve source {}`",
            source.id
        ),
    })
}

fn validate_source_pack(
    paths: &StorePaths,
    source: &SourceConfig,
    pack_id: &str,
    expected_commit: Option<&str>,
) -> DaloResult<String> {
    if git::is_dirty(&source.path)? {
        return Err(DaloError::DirtySource {
            source_id: source.id.clone(),
            path: source.path.clone(),
        });
    }
    let pack_path = crate::source::scoped_source_root(&source.path, source.subpath.as_deref())?
        .join("instructions")
        .join(format!("{pack_id}.md"));
    let metadata = fs::symlink_metadata(&pack_path)
        .map_err(|_| source_instruction_pack_not_found(source, pack_id))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(DaloError::StateError {
            reason: format!(
                "instruction pack `{}` must be a regular, non-symlink file",
                pack_ref(&source.id, pack_id)
            ),
        });
    }
    if !git::is_tracked_file(&source.path, &pack_path)? {
        return Err(DaloError::StateError {
            reason: format!(
                "instruction pack `{}` is not tracked by its source commit; commit it before enabling the pack",
                pack_ref(&source.id, pack_id)
            ),
        });
    }
    let commit = git::rev_parse_head(&source.path)?;
    if let Some(expected) = expected_commit
        && expected != commit
    {
        return Err(DaloError::StateError {
            reason: format!(
                "instruction pack `{}` was enabled from commit `{expected}`, but the source checkout is now `{commit}`; review and re-enable the pack",
                pack_ref(&source.id, pack_id)
            ),
        });
    }
    if source.kind == SourceKind::Catalog {
        let source_lock = crate::catalog::read_source_lock(paths)?;
        let locked_commit = source_lock
            .catalog(&source.id)
            .map(|locked| locked.commit.as_str())
            .ok_or_else(|| DaloError::StateError {
                reason: format!(
                    "catalog source `{}` has no pinned source-lock entry; run `dalo source refresh {}` before enabling instructions",
                    source.id, source.id
                ),
            })?;
        if locked_commit != commit {
            return Err(DaloError::StateError {
                reason: format!(
                    "catalog source `{}` checkout `{commit}` does not match its pinned commit `{locked_commit}`",
                    source.id
                ),
            });
        }
    }
    Ok(commit)
}

fn read_pack_from_dir(dir: &Path, pack_id: &str) -> DaloResult<InstructionPack> {
    let path = dir.join(format!("{pack_id}.md"));
    let body = open_pack_directory(dir)
        .and_then(|directory| read_pack(&directory, pack_id))
        .map_err(|_| DaloError::InstructionPackNotFound {
            pack_id: pack_id.to_owned(),
            path: path.clone(),
            suggestion: None,
        })?;
    Ok(InstructionPack {
        id: pack_id.to_owned(),
        version: parse_version(&body),
        body,
    })
}

fn read_source_pack(source: &SourceConfig, pack_id: &str) -> DaloResult<InstructionPack> {
    let dir = crate::source::scoped_source_root(&source.path, source.subpath.as_deref())?
        .join("instructions");
    let body = open_pack_directory(&dir)
        .and_then(|directory| read_pack(&directory, pack_id))
        .map_err(|_| source_instruction_pack_not_found(source, pack_id))?;
    Ok(InstructionPack {
        id: pack_id.to_owned(),
        version: parse_version(&body),
        body,
    })
}

fn open_pack_directory(dir: &Path) -> std::io::Result<std::os::fd::OwnedFd> {
    Ok(fs_at::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

fn read_pack(directory: &std::os::fd::OwnedFd, id: &str) -> std::io::Result<String> {
    if !is_valid_pack_id(id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid instruction pack ID",
        ));
    }
    let file = fs::File::from(fs_at::openat(
        directory,
        format!("{id}.md").as_str(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_INSTRUCTION_PACK_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "instruction pack must be a regular file of at most 256 KiB",
        ));
    }
    let mut body = String::new();
    file.take(MAX_INSTRUCTION_PACK_BYTES + 1)
        .read_to_string(&mut body)?;
    if body.len() as u64 > MAX_INSTRUCTION_PACK_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "instruction pack exceeds 256 KiB",
        ));
    }
    Ok(body)
}

fn source_instruction_pack_not_found(source: &SourceConfig, pack_id: &str) -> DaloError {
    let mut packs = Vec::new();
    let source_root = crate::source::scoped_source_root(&source.path, source.subpath.as_deref())
        .unwrap_or_else(|_| source.path.clone());
    scan_pack_dir(
        &source_root.join("instructions"),
        &source.id,
        &BTreeSet::new(),
        &mut packs,
    );
    DaloError::source_instruction_pack_not_found(
        pack_ref(&source.id, pack_id),
        pack_id,
        packs.into_iter().map(|pack| pack.id).collect(),
    )
}

/// Enable a local or source-qualified pack: render its managed block into `target` and record it in
/// the user lock. Idempotent: enabling an already-active pack re-renders the block
/// and updates the lock entry in place.
pub fn enable_pack(
    paths: &StorePaths,
    selector: &str,
    target: &Path,
    dry_run: bool,
) -> DaloResult<InstructionPackReport> {
    enable_pack_with_logical_targets(paths, selector, target, &[], dry_run)
}

fn enable_pack_with_logical_targets(
    paths: &StorePaths,
    selector: &str,
    target: &Path,
    logical_targets: &[String],
    dry_run: bool,
) -> DaloResult<InstructionPackReport> {
    enable_pack_with_lock_writer(
        paths,
        selector,
        target,
        logical_targets,
        dry_run,
        store::write_user_lock,
    )
}

fn enable_pack_with_lock_writer<F>(
    paths: &StorePaths,
    selector: &str,
    target: &Path,
    logical_targets: &[String],
    dry_run: bool,
    write_lock: F,
) -> DaloResult<InstructionPackReport>
where
    F: FnOnce(&StorePaths, &crate::lockfile::UserLock) -> DaloResult<()>,
{
    let named_path = target;
    let target = normalize_target_path(target)?;
    let resolved = resolve_pack(paths, selector)?;
    let pack = resolved.pack;
    let marker_id = marker_id(&resolved.source_id, &pack.id);
    let mut lock = store::read_user_lock(paths)?;
    let _target_lock = acquire_target_lock(paths, &target)?;
    let snapshot = target_snapshot(&target)?;
    let existing = snapshot.content.clone().unwrap_or_default();
    let rendered = render_pack_block_for_enable(
        paths,
        true,
        &lock,
        &resolved.source_id,
        &pack.id,
        &target,
        &existing,
        &marker_id,
        &pack.body,
    )?;
    if !dry_run {
        let named = named_file_matcher(paths, &lock.active_instruction_packs, &target);
        // Re-enabling an active global or `--target` binding for its own
        // file keeps its logical targets while one of them is still
        // configured, so it stays that kind of binding. An entry whose
        // targets all left config.toml becomes a plain file binding: the
        // file is what the person asked for now.
        let configured = store::read_state(paths)
            .map(|state| state.targets)
            .unwrap_or_default();
        let delivers_to_configured = |entry: &LockedInstructionPack| {
            entry
                .logical_targets
                .iter()
                .any(|id| configured.iter().any(|state| &state.id == id))
        };
        // A global delivery whose targets all left config.toml is an orphan
        // that naming the file turns into a plain file binding. A `--target`
        // delivery is kept even when its target is not configured.
        let global = store::read_config(paths)
            .map(|config| config.instructions.global)
            .unwrap_or_default()
            .iter()
            .filter_map(|selector| canonical_pack_ref(selector).ok())
            .collect::<BTreeSet<_>>();
        let is_global = global.contains(&pack_ref(&resolved.source_id, &pack.id));
        let live_delivery = |entry: &LockedInstructionPack| {
            !entry.logical_targets.is_empty() && (!is_global || delivers_to_configured(entry))
        };
        // A file that is no target's own instruction file, such as a project
        // file a target's file links to, gets an explicit file binding of
        // its own. The target's delivery to it stays a separate entry, so a
        // later global disable or unlink retires only that one.
        // Decided by the path as named, before its final link is resolved:
        // `~/.claude/CLAUDE.md` names Claude's file even when it links to a
        // project file.
        let names_target_file =
            crate::target::names_native_instruction_file(named_path, &configured);
        let file_binding = |entry: &LockedInstructionPack| {
            is_explicit_file_binding(paths, entry, &[])
                && is_explicit_file_binding(paths, entry, &configured)
        };
        let explicit_scope = !logical_targets.is_empty();
        let logical_targets = if explicit_scope {
            logical_targets.to_vec()
        } else if names_target_file {
            lock.active_instruction_packs
                .iter()
                .find(|entry| {
                    entry.source_id == resolved.source_id
                        && entry.pack_id == pack.id
                        && named(entry)
                        && delivers_to_configured(entry)
                })
                .map(|entry| entry.logical_targets.clone())
                .or_else(|| {
                    // With no delivery to take over, a configured target's
                    // file named through a link to another file becomes
                    // that target's delivery. Recorded by the file it
                    // resolves to without a target, it would read as a
                    // binding of that other file.
                    fs::symlink_metadata(named_path)
                        .is_ok_and(|metadata| metadata.file_type().is_symlink())
                        .then(|| {
                            crate::target::native_instruction_file_owner(named_path, &configured)
                        })
                        .flatten()
                        .map(|owner| vec![owner])
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let rendered_block_hash = Some(block_sha256(&render_pack_managed_block_with_line_ending(
            &marker_id, &pack.body, "\n",
        )?));
        // Other bindings of the same file stay next to the new entry: a
        // project file's binding when a target's own file is named, and a
        // live target delivery when the project file is named. They now
        // hold this render.
        let kept_delivery = |entry: &LockedInstructionPack| {
            !explicit_scope
                && if names_target_file {
                    file_binding(entry)
                } else {
                    live_delivery(entry)
                }
        };
        for entry in &mut lock.active_instruction_packs {
            if entry.source_id == resolved.source_id
                && entry.pack_id == pack.id
                && named(entry)
                && kept_delivery(entry)
            {
                entry.commit.clone_from(&resolved.commit);
                entry.version.clone_from(&pack.version);
                entry.rendered_block_hash.clone_from(&rendered_block_hash);
            }
        }
        lock.active_instruction_packs.retain(|entry| {
            !(entry.source_id == resolved.source_id
                && entry.pack_id == pack.id
                && named(entry)
                && !kept_delivery(entry))
        });
        lock.active_instruction_packs.push(LockedInstructionPack {
            pack_id: pack.id.clone(),
            target: target.clone(),
            logical_targets,
            source_id: resolved.source_id.clone(),
            commit: resolved.commit,
            version: pack.version,
            rendered_block_hash,
        });
        sort_instruction_lock_entries(&mut lock.active_instruction_packs);
        let written_identity = write_target_if_unchanged(&snapshot, &rendered)?;
        if let Err(error) = write_lock(paths, &lock) {
            return Err(restore_target_after_error(
                snapshot,
                &rendered,
                written_identity,
                error,
            ));
        }
    }

    Ok(InstructionPackReport {
        pack_id: pack.id,
        source_id: resolved.source_id,
        target,
        action: "enabled".to_owned(),
        dry_run,
        warning: None,
    })
}

pub(crate) fn sort_instruction_lock_entries(entries: &mut [LockedInstructionPack]) {
    entries.sort_by(|left, right| {
        left.source_id
            .cmp(&right.source_id)
            .then_with(|| left.pack_id.cmp(&right.pack_id))
            .then(left.target.cmp(&right.target))
    });
}

/// Adopt an edited active source-backed block into a new local pack.
///
/// Replaces only this target's managed markers and lock entry. The local Git
/// source is left uncommitted; other targets and the upstream source stay intact.
/// Refuses existing local packs, ambiguous targets, dirty sources and blocks
/// whose content cannot be represented by the existing pack renderer.
/// The caller must hold the store lock for a real mutation.
pub fn adopt_pack(
    paths: &StorePaths,
    selector: &str,
    target: Option<&Path>,
    dry_run: bool,
) -> DaloResult<InstructionAdoptReport> {
    adopt_pack_with_lock_writer(paths, selector, target, dry_run, store::write_user_lock)
}

fn adopt_pack_with_lock_writer<F>(
    paths: &StorePaths,
    selector: &str,
    target: Option<&Path>,
    dry_run: bool,
    write_lock: F,
) -> DaloResult<InstructionAdoptReport>
where
    F: FnOnce(&StorePaths, &crate::lockfile::UserLock) -> DaloResult<()>,
{
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    if source_id == "local" {
        return Err(adopt_blocked(
            "adopt requires a source-qualified team or catalog pack; edit an existing local pack directly",
        ));
    }
    let requested_target = target.map(normalize_target_path).transpose()?;
    let mut lock = store::read_user_lock(paths)?;
    let mut matches = Vec::new();
    for (index, entry) in lock.active_instruction_packs.iter().enumerate() {
        let target = lock_entry_target_path(paths, &entry.target);
        if entry.source_id == source_id
            && entry.pack_id == pack_id
            && requested_target.as_ref().is_none_or(|requested| {
                target == *requested
                    || fs::canonicalize(&target)
                        .ok()
                        .zip(fs::canonicalize(requested).ok())
                        .is_some_and(|(left, right)| left == right)
            })
        {
            matches.push((index, target));
        }
    }
    // Several bindings can share one file, for example a target's delivery
    // and a project file its instruction file links to. They hold one
    // block and are adopted together, each keeping its own scope.
    let files = matches
        .iter()
        .map(|(_, target)| physical_target(target))
        .collect::<BTreeSet<_>>();
    if files.len() != 1 {
        return Err(adopt_blocked(if matches.is_empty() {
            "no matching active instruction pack; specify an active source-qualified pack and target file"
        } else {
            "pack is active in several files; specify one target FILE to adopt"
        }));
    }
    let entry_index = matches[0].0;
    // The file the person named is the one adopted; without a name, the
    // single file every binding resolves to.
    let target = requested_target.unwrap_or_else(|| matches[0].1.clone());
    let expected_file = files
        .into_iter()
        .next()
        .expect("exactly one shared file was checked");
    let entry = &lock.active_instruction_packs[entry_index];
    let resolved = resolve_pack(paths, selector)?;
    let source_commit = entry
        .commit
        .as_ref()
        .ok_or_else(|| adopt_blocked("active source pack has no commit provenance"))?;
    for (index, _) in &matches {
        let commit = lock.active_instruction_packs[*index].commit.as_ref();
        if commit.is_none() {
            return Err(adopt_blocked("active source pack has no commit provenance"));
        }
        if resolved.commit.as_ref() != commit {
            return Err(adopt_blocked(
                "source revision changed since activation; review and re-enable the source pack before adoption",
            ));
        }
    }
    let _target_lock = if dry_run {
        None
    } else {
        Some(acquire_target_lock(paths, &target)?)
    };
    let snapshot = target_snapshot(&target)?;
    // The bindings were matched before the file was locked. A link that
    // changed meanwhile would adopt another file's block, or convert an
    // entry whose file still holds the source block.
    if physical_target(&target) != expected_file
        || matches
            .iter()
            .any(|(_, matched)| physical_target(matched) != expected_file)
    {
        return Err(adopt_blocked(
            "the files of this pack changed during adoption; run the command again",
        ));
    }
    let content = snapshot
        .content
        .as_deref()
        .ok_or_else(|| adopt_blocked("instruction target is missing"))?;
    let marker = lock_marker_id(entry);
    let (start, end) = find_block(content, &marker)?
        .ok_or_else(|| adopt_blocked("active managed block is missing"))?;
    if (start != 0 && !content[..start].ends_with('\n'))
        || (end != content.len()
            && !content[end..].starts_with('\n')
            && !content[end..].starts_with("\r\n"))
    {
        return Err(adopt_blocked("managed markers must occupy their own lines"));
    }
    let line_ending = line_ending_for(content);
    let expected =
        render_pack_managed_block_with_line_ending(&marker, &resolved.pack.body, line_ending)?;
    let legacy = render_legacy_pack_managed_block_with_line_ending(
        &marker,
        &resolved.pack.body,
        line_ending,
    )?;
    if content[start..end] == expected || content[start..end] == legacy {
        return Err(adopt_blocked("managed block has no edits to adopt"));
    }
    let body = content[start + start_marker(&marker).len()..end - end_marker(&marker).len()]
        .strip_prefix(line_ending)
        .and_then(|body| body.strip_suffix(line_ending))
        .ok_or_else(|| adopt_blocked("managed markers must occupy their own lines"))?;
    validate_body_markers(&marker, body)?;
    if body.trim().is_empty() {
        return Err(adopt_blocked("edited instruction body is empty"));
    }
    let local_marker = marker_id("local", &pack_id);
    let named = named_file_matcher(paths, &lock.active_instruction_packs, &target);
    if find_block(content, &local_marker)?.is_some()
        || lock.active_instruction_packs.iter().any(|candidate| {
            candidate.source_id == "local" && candidate.pack_id == pack_id && named(candidate)
        })
    {
        return Err(adopt_blocked(
            "target already has an active local block for this pack",
        ));
    }
    let local_content = format!("version: 1\n\n{body}\n");
    let local_block =
        render_pack_managed_block_with_line_ending(&local_marker, &local_content, line_ending)?;
    let renamed_block = format!(
        "{}{line_ending}{body}{line_ending}{}",
        start_marker(&local_marker),
        end_marker(&local_marker)
    );
    if local_block != renamed_block {
        return Err(adopt_blocked(
            "edited body cannot be rendered without changing content; check leading metadata and blank lines before adoption",
        ));
    }
    for directory in [&paths.local_dir, &paths.local_instructions_dir] {
        let metadata = fs::symlink_metadata(directory)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(adopt_blocked(
                "local instruction directories must be real, non-symlink directories",
            ));
        }
    }
    let local_path = paths.local_instructions_dir.join(format!("{pack_id}.md"));
    match fs::symlink_metadata(&local_path) {
        Ok(_) => {
            return Err(adopt_blocked(format!(
                "local pack `{}` already exists; adoption never overwrites it",
                local_path.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let report = InstructionAdoptReport {
        source_ref: pack_ref(&source_id, &pack_id),
        pack_id: pack_id.clone(),
        target: target.clone(),
        local_path: local_path.clone(),
        source_commit: source_commit.clone(),
        body: body.to_owned(),
        dry_run,
    };
    if dry_run {
        return Ok(report);
    }
    let mut rendered = String::with_capacity(content.len());
    rendered.push_str(&content[..start]);
    rendered.push_str(&local_block);
    rendered.push_str(&content[end..]);
    // Stage in the destination directory, then publish without replacing any
    // concurrently created file. Retain identity for conservative rollback.
    let mut temp = NamedTempFile::new_in(&paths.local_instructions_dir)?;
    temp.write_all(local_content.as_bytes())?;
    temp.as_file().sync_all()?;
    let file = temp
        .persist_noclobber(&local_path)
        .map_err(|error| DaloError::Io(error.error))?;
    let identity = target_identity(&file.metadata()?);
    for (index, matched) in &matches {
        lock.active_instruction_packs[*index] = LockedInstructionPack {
            source_id: "local".to_owned(),
            pack_id: pack_id.clone(),
            target: matched.clone(),
            logical_targets: lock.active_instruction_packs[*index]
                .logical_targets
                .clone(),
            commit: None,
            version: Some("1".to_owned()),
            rendered_block_hash: Some(block_sha256(&local_block)),
        };
    }
    sort_instruction_lock_entries(&mut lock.active_instruction_packs);
    // The file lock taken for the write can wait on another process, and a
    // link may change meanwhile. Every matched binding must still resolve to
    // the written file before the lock converts it; otherwise the write is
    // rolled back like a failed lock write.
    let ensure_matches_unchanged = || {
        if matches
            .iter()
            .any(|(_, matched)| physical_target(matched) != expected_file)
        {
            Err(adopt_blocked(
                "the files of this pack changed during adoption; run the command again",
            ))
        } else {
            Ok(())
        }
    };
    let result = match sync_target_parent(&paths.local_instructions_dir)
        .and_then(|()| write_target_if_unchanged(&snapshot, &rendered))
    {
        Ok(written_identity) => {
            match ensure_matches_unchanged().and_then(|()| write_lock(paths, &lock)) {
                Ok(()) => Ok(()),
                Err(error) => match restore_target(snapshot, &rendered, written_identity) {
                    Ok(()) => Err(error),
                    Err(restore_error) => {
                        return Err(adopt_blocked(format!(
                            "{error}; target restoration failed: {restore_error}; adopted pack was retained at `{}` for recovery",
                            local_path.display()
                        )));
                    }
                },
            }
        }
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        if let Err(cleanup_error) = remove_adopted_pack(&local_path, identity, &local_content) {
            return Err(adopt_blocked(format!(
                "{error}; could not roll back local pack: {cleanup_error}"
            )));
        }
        return Err(error);
    }
    Ok(report)
}

fn adopt_blocked(reason: impl Into<String>) -> DaloError {
    DaloError::StateError {
        reason: reason.into(),
    }
}

fn remove_adopted_pack(path: &Path, identity: TargetIdentity, content: &str) -> DaloResult<()> {
    if fs::symlink_metadata(path)?.file_type().is_symlink()
        || !target_has_identity_and_content(path, identity, content)?
    {
        return Err(adopt_blocked(
            "local pack changed during rollback; newer content was preserved",
        ));
    }
    remove_target_if_unchanged(path, identity, content)
}

/// The canonical reference of a globally enabled pack when `file` is the
/// native global instruction file of a linked target.
///
/// `dalo sync` re-renders a global pack into every such file, so removing it
/// from one of them through a file binding would not stick.
pub fn global_pack_for_linked_file(
    paths: &StorePaths,
    selector: &str,
    file: &Path,
) -> DaloResult<Option<String>> {
    if crate::project::is_project_store(&paths.root) {
        return Ok(None);
    }
    let canonical = canonical_pack_ref(selector)?;
    let config = store::read_config(paths)?;
    if !globally_enabled_pack_refs(&config).contains(&canonical) {
        return Ok(None);
    }
    let target = normalize_target_path(file)?;
    let resolved_target = fs::canonicalize(&target).ok();
    let state = store::read_state(paths)?;
    let linked = crate::target::resolve_linked_instruction_files(&state.targets)?;
    let is_linked_destination = linked.destinations.iter().any(|destination| {
        destination.path == target
            || resolved_target.as_ref().is_some_and(|resolved| {
                fs::canonicalize(&destination.path).is_ok_and(|other| other == *resolved)
            })
    });
    Ok(is_linked_destination.then_some(canonical))
}

/// Disable a pack: remove its managed block from `target` and drop its lock entry.
pub fn disable_pack(
    paths: &StorePaths,
    selector: &str,
    target: &Path,
    dry_run: bool,
) -> DaloResult<InstructionPackReport> {
    disable_pack_with_lock_writer(paths, selector, target, dry_run, store::write_user_lock)
}

fn disable_pack_with_lock_writer<F>(
    paths: &StorePaths,
    selector: &str,
    target: &Path,
    dry_run: bool,
    write_lock: F,
) -> DaloResult<InstructionPackReport>
where
    F: FnOnce(&StorePaths, &crate::lockfile::UserLock) -> DaloResult<()>,
{
    let (source_id, pack_id) = parse_pack_selector(selector)?;
    let target = normalize_target_path(target)?;
    let mut lock = store::read_user_lock(paths)?;
    let _target_lock = acquire_target_lock(paths, &target)?;
    let snapshot = target_snapshot(&target)?;
    let existing = snapshot.content.clone().unwrap_or_default();
    let before = lock.active_instruction_packs.len();
    let PackRemovalPlan {
        rendered: updated,
        action,
        warning,
    } = plan_pack_removal(
        paths, true, selector, &source_id, &pack_id, &target, &existing, &lock, dry_run,
    )?;

    let named = named_file_matcher(paths, &lock.active_instruction_packs, &target);
    lock.active_instruction_packs.retain(|entry| {
        !(entry.source_id == source_id && entry.pack_id == pack_id && named(entry))
    });
    if !dry_run {
        if let Some(updated) = updated {
            let written_identity = write_target_if_unchanged(&snapshot, &updated)?;
            if lock.active_instruction_packs.len() != before
                && let Err(error) = write_lock(paths, &lock)
            {
                return Err(restore_target_after_error(
                    snapshot,
                    &updated,
                    written_identity,
                    error,
                ));
            }
        } else if lock.active_instruction_packs.len() != before {
            write_lock(paths, &lock)?;
        }
    }

    Ok(InstructionPackReport {
        pack_id,
        source_id,
        target,
        action,
        dry_run,
        warning,
    })
}

fn normalize_target_path(target: &Path) -> DaloResult<PathBuf> {
    let absolute = store::absolute_path(target)?;
    Ok(lexically_normalize(&absolute))
}

/// Whether `entry` was rendered into `target`, by spelling or because both
/// resolve to one file.
///
/// A relative entry, as legacy locks record it, is resolved against the
/// store like everywhere else, never against the working directory.
pub(crate) fn targets_match(
    paths: &StorePaths,
    entry: &LockedInstructionPack,
    target: &Path,
) -> bool {
    let recorded = lock_entry_target_path(paths, &entry.target);
    entry.target == target
        || recorded == target
        || fs::canonicalize(&recorded)
            .ok()
            .zip(fs::canonicalize(target).ok())
            .is_some_and(|(left, right)| left == right)
}

/// [`targets_match`] for a command that names one file, `target`, given
/// every lock entry in `entries`.
///
/// Releases before 2.0 recorded some explicit bindings relative to the
/// folder they were enabled from. A file the person names on the command
/// line therefore also matches a relative entry that names it from the
/// working directory, but only where that reading is unambiguous: nothing
/// exists at the entry's path resolved against the store, and no entry of
/// the same pack already reaches `target` on its own. Otherwise the relative
/// entry belongs to the store file and is left alone. Global, `--target`,
/// and sync decisions never use this: they resolve relative entries against
/// the store only.
fn named_file_matcher<'a>(
    paths: &'a StorePaths,
    entries: &[LockedInstructionPack],
    target: &Path,
) -> impl Fn(&LockedInstructionPack) -> bool + use<'a> {
    let covered = entries
        .iter()
        .filter(|entry| targets_match(paths, entry, target))
        .map(|entry| (entry.source_id.clone(), entry.pack_id.clone()))
        .collect::<BTreeSet<_>>();
    let target = target.to_path_buf();
    move |entry: &LockedInstructionPack| {
        targets_match(paths, entry, &target)
            || (entry.target.is_relative()
                && !covered.contains(&(entry.source_id.clone(), entry.pack_id.clone()))
                && fs::symlink_metadata(lock_entry_target_path(paths, &entry.target))
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                && normalize_target_path(&entry.target)
                    .is_ok_and(|normalized| normalized == target))
    }
}

fn lexically_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::Normal(segment) => normalized.push(segment),
        }
    }
    normalized
}

#[cfg(test)]
fn read_target(target: &Path) -> DaloResult<String> {
    match read_instruction_file(target) {
        Ok(content) => Ok(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

#[derive(Debug)]
struct TargetSnapshot {
    target: PathBuf,
    content: Option<String>,
    identity: Option<TargetIdentity>,
}

/// Stable identity for a target inode. A path can be replaced by another file
/// while an operation is in flight; checking this identity prevents rollback
/// from touching the replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TargetIdentity {
    device: u64,
    inode: u64,
}

/// File metadata that must survive an inode replacement.
#[derive(Debug)]
struct TargetAttributes {
    permissions: fs::Permissions,
    owner: TargetOwner,
}

/// Unix ownership for an instruction target.
#[derive(Debug, Clone, Copy)]
struct TargetOwner {
    uid: u32,
    gid: u32,
}

fn target_identity(metadata: &fs::Metadata) -> TargetIdentity {
    TargetIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    }
}

fn target_attributes(metadata: &fs::Metadata) -> TargetAttributes {
    TargetAttributes {
        permissions: metadata.permissions(),
        owner: TargetOwner {
            uid: metadata.uid(),
            gid: metadata.gid(),
        },
    }
}

/// Advisory lock held while a target is read, rendered, replaced, or rolled back.
/// The lock is keyed by the normalized target path and intentionally lives in the
/// Dalo store so missing targets can be serialized before their first write.
#[derive(Debug)]
struct TargetLock {
    _file: fs::File,
}

fn target_lock_path(paths: &StorePaths, target: &Path) -> PathBuf {
    let digest = Sha256::digest(target.to_string_lossy().as_bytes());
    let suffix = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    paths.root.join(format!(".target-{suffix}.lock"))
}

fn acquire_target_lock(paths: &StorePaths, target: &Path) -> DaloResult<TargetLock> {
    let lock_path = target_lock_path(paths, target);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)?;
    file.lock()?;
    Ok(TargetLock { _file: file })
}

/// Reads an instruction file as UTF-8 text, following symlinks but never
/// blocking: a FIFO or other special file in its place fails at once
/// instead of waiting for a writer.
fn read_instruction_file(path: &Path) -> std::io::Result<String> {
    crate::store_io::read_regular_text(path)
}

fn target_snapshot(target: &Path) -> DaloResult<TargetSnapshot> {
    let target = writable_target_path(target)?;
    match read_instruction_file(&target) {
        Ok(content) => {
            let metadata = fs::metadata(&target)?;
            Ok(TargetSnapshot {
                target,
                content: Some(content),
                identity: Some(target_identity(&metadata)),
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(TargetSnapshot {
            target,
            content: None,
            identity: None,
        }),
        Err(source) => Err(DaloError::IoAt {
            op: "read",
            path: target,
            source,
        }),
    }
}

fn write_target_if_unchanged(
    snapshot: &TargetSnapshot,
    content: &str,
) -> DaloResult<TargetIdentity> {
    let mut file = match snapshot.identity {
        Some(_) => Some(
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(&snapshot.target)
                .map_err(|error| {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        target_changed(snapshot)
                    } else {
                        error.into()
                    }
                })?,
        ),
        None => None,
    };
    let permissions = if let Some(file) = file.as_mut() {
        // The target-specific store lock serializes Dalo operations. This
        // inode lock also cooperates with editors that use advisory locks;
        // identity and content checks below detect other completed edits.
        file.lock()?;
        let metadata = file.metadata()?;
        if snapshot
            .identity
            .is_some_and(|expected| expected != target_identity(&metadata))
            || read_locked_target(file)? != snapshot.content.as_deref().unwrap_or_default()
        {
            return Err(target_changed(snapshot));
        }
        Some(target_attributes(&metadata))
    } else {
        None
    };

    replace_target_if_unchanged(snapshot, content, permissions)?;
    let metadata = fs::metadata(&snapshot.target)?;
    let identity = target_identity(&metadata);
    if !target_has_identity_and_content(&snapshot.target, identity, content)? {
        return Err(target_changed(snapshot));
    }
    Ok(identity)
}

fn read_locked_target(file: &mut fs::File) -> DaloResult<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut content = String::new();
    file.read_to_string(&mut content)?;
    Ok(content)
}

/// Replace the target only if it still matches the pre-render snapshot.
///
/// The temporary file shares the target's directory, so `persist` is a rename
/// on the same filesystem. The target is never truncated in place: a crash
/// before the rename leaves the user's previous content intact, while a crash
/// after it leaves either the complete old file or the complete new file.
fn replace_target_if_unchanged(
    snapshot: &TargetSnapshot,
    content: &str,
    attributes: Option<TargetAttributes>,
) -> DaloResult<()> {
    replace_target_if_unchanged_with(snapshot, content, attributes, || Ok(()), sync_target_parent)
}

fn replace_target_if_unchanged_with<BeforeReplace, SyncParent>(
    snapshot: &TargetSnapshot,
    content: &str,
    attributes: Option<TargetAttributes>,
    before_replace: BeforeReplace,
    sync_parent: SyncParent,
) -> DaloResult<()>
where
    BeforeReplace: FnOnce() -> DaloResult<()>,
    SyncParent: Fn(&Path) -> DaloResult<()>,
{
    replace_target_if_unchanged_with_file_operations(
        snapshot,
        content,
        attributes,
        before_replace,
        sync_parent,
        exchange_paths,
        restore_temp_ownership,
    )
}

fn replace_target_if_unchanged_with_file_operations<
    BeforeReplace,
    SyncParent,
    ExchangePaths,
    RestoreOwnership,
>(
    snapshot: &TargetSnapshot,
    content: &str,
    attributes: Option<TargetAttributes>,
    before_replace: BeforeReplace,
    sync_parent: SyncParent,
    exchange_paths: ExchangePaths,
    restore_ownership: RestoreOwnership,
) -> DaloResult<()>
where
    BeforeReplace: FnOnce() -> DaloResult<()>,
    SyncParent: Fn(&Path) -> DaloResult<()>,
    ExchangePaths: Fn(&Path, &Path) -> rustix::io::Result<()>,
    RestoreOwnership: Fn(&fs::File, TargetOwner) -> rustix::io::Result<()>,
{
    let parent = snapshot
        .target
        .parent()
        .ok_or_else(|| DaloError::InvalidArgument {
            reason: format!(
                "instruction target `{}` has no parent directory",
                snapshot.target.display()
            ),
        })?;
    if snapshot.identity.is_none() && !parent.exists() {
        fs::create_dir_all(parent)?;
    }
    let temp_file = stage_target_content(parent, content, attributes.as_ref(), &restore_ownership)?;
    before_replace()?;
    let operations = TargetReplacementOperations {
        sync_parent: &sync_parent,
        exchange_paths: &exchange_paths,
        restore_ownership: &restore_ownership,
    };

    if snapshot.identity.is_some() {
        replace_existing_target(
            snapshot,
            content,
            parent,
            temp_file,
            attributes.as_ref(),
            &operations,
        )
    } else {
        replace_missing_target(snapshot, content, parent, temp_file, operations.sync_parent)
    }
}

struct TargetReplacementOperations<'a, SyncParent, ExchangePaths, RestoreOwnership> {
    sync_parent: &'a SyncParent,
    exchange_paths: &'a ExchangePaths,
    restore_ownership: &'a RestoreOwnership,
}

fn stage_target_content<RestoreOwnership>(
    parent: &Path,
    content: &str,
    attributes: Option<&TargetAttributes>,
    restore_ownership: &RestoreOwnership,
) -> DaloResult<NamedTempFile>
where
    RestoreOwnership: Fn(&fs::File, TargetOwner) -> rustix::io::Result<()>,
{
    let mut temp_file = NamedTempFile::new_in(parent)?;
    if let Some(attributes) = attributes {
        // `chown` can clear permission bits, so set ownership before the mode.
        // An EPERM only means the caller cannot preserve foreign ownership; the
        // existing target was already opened for writing before reaching here.
        match restore_ownership(temp_file.as_file(), attributes.owner) {
            Ok(()) | Err(Errno::PERM) => {}
            Err(error) => return Err(std::io::Error::from(error).into()),
        }
        temp_file
            .as_file()
            .set_permissions(attributes.permissions.clone())?;
    }
    temp_file.write_all(content.as_bytes())?;
    temp_file.flush()?;
    temp_file.as_file().sync_all()?;
    Ok(temp_file)
}

fn restore_temp_ownership(file: &fs::File, owner: TargetOwner) -> rustix::io::Result<()> {
    fchown(
        file,
        Some(Uid::from_raw(owner.uid)),
        Some(Gid::from_raw(owner.gid)),
    )
}

/// Atomically swap the staged content with an existing target. The displaced
/// file remains at the temporary path until its identity and content have been
/// verified, so a concurrent pathname replacement is restored instead of lost.
fn replace_existing_target<SyncParent, ExchangePaths, RestoreOwnership>(
    snapshot: &TargetSnapshot,
    content: &str,
    parent: &Path,
    temp_file: NamedTempFile,
    attributes: Option<&TargetAttributes>,
    operations: &TargetReplacementOperations<'_, SyncParent, ExchangePaths, RestoreOwnership>,
) -> DaloResult<()>
where
    SyncParent: Fn(&Path) -> DaloResult<()>,
    ExchangePaths: Fn(&Path, &Path) -> rustix::io::Result<()>,
    RestoreOwnership: Fn(&fs::File, TargetOwner) -> rustix::io::Result<()>,
{
    let staged_identity = target_identity(&temp_file.as_file().metadata()?);
    let temp_path = temp_file.into_temp_path();
    match (operations.exchange_paths)(&temp_path, &snapshot.target) {
        Ok(()) => {}
        Err(Errno::INVAL | Errno::NOTSUP) => {
            return replace_existing_target_without_exchange(
                snapshot,
                content,
                parent,
                staged_identity,
                temp_path,
                attributes,
                operations,
            );
        }
        Err(error) => return Err(std::io::Error::from(error).into()),
    }

    if !path_matches_snapshot(&temp_path, snapshot)? {
        return Err(restore_exchanged_target(
            snapshot,
            content,
            staged_identity,
            temp_path,
            parent,
            operations,
            target_changed(snapshot),
        ));
    }
    if let Err(error) = (operations.sync_parent)(parent) {
        return Err(restore_exchanged_target(
            snapshot,
            content,
            staged_identity,
            temp_path,
            parent,
            operations,
            error,
        ));
    }
    Ok(())
}

/// Replace an existing target on filesystems without an exchange rename.
///
/// This verifies the snapshot immediately before a normal same-directory rename.
/// Unlike an exchange, the rename cannot detect a pathname replacement in the
/// tiny interval after that check, so this path is reserved for filesystems that
/// reject exchange semantics altogether.
fn replace_existing_target_without_exchange<SyncParent, ExchangePaths, RestoreOwnership>(
    snapshot: &TargetSnapshot,
    content: &str,
    parent: &Path,
    staged_identity: TargetIdentity,
    temp_path: tempfile::TempPath,
    attributes: Option<&TargetAttributes>,
    operations: &TargetReplacementOperations<'_, SyncParent, ExchangePaths, RestoreOwnership>,
) -> DaloResult<()>
where
    SyncParent: Fn(&Path) -> DaloResult<()>,
    ExchangePaths: Fn(&Path, &Path) -> rustix::io::Result<()>,
    RestoreOwnership: Fn(&fs::File, TargetOwner) -> rustix::io::Result<()>,
{
    if !path_matches_snapshot(&snapshot.target, snapshot)? {
        return Err(target_changed(snapshot));
    }
    fs::rename(&temp_path, &snapshot.target)?;
    if let Err(error) = (operations.sync_parent)(parent) {
        return Err(restore_renamed_target(
            snapshot,
            content,
            staged_identity,
            parent,
            attributes,
            operations,
            error,
        ));
    }
    Ok(())
}

fn replace_missing_target<SyncParent>(
    snapshot: &TargetSnapshot,
    content: &str,
    parent: &Path,
    temp_file: NamedTempFile,
    sync_parent: &SyncParent,
) -> DaloResult<()>
where
    SyncParent: Fn(&Path) -> DaloResult<()>,
{
    let staged_identity = target_identity(&temp_file.as_file().metadata()?);
    temp_file
        .persist_noclobber(&snapshot.target)
        .map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                target_changed(snapshot)
            } else {
                error.error.into()
            }
        })?;
    if let Err(error) = sync_parent(parent) {
        return Err(restore_new_target_after_sync_failure(
            snapshot,
            content,
            staged_identity,
            parent,
            sync_parent,
            error,
        ));
    }
    Ok(())
}

fn exchange_paths(left: &Path, right: &Path) -> rustix::io::Result<()> {
    renameat_with(CWD, left, CWD, right, RenameFlags::EXCHANGE)
}

fn restore_exchanged_target<SyncParent, ExchangePaths, RestoreOwnership>(
    snapshot: &TargetSnapshot,
    content: &str,
    staged_identity: TargetIdentity,
    temp_path: tempfile::TempPath,
    parent: &Path,
    operations: &TargetReplacementOperations<'_, SyncParent, ExchangePaths, RestoreOwnership>,
    original_error: DaloError,
) -> DaloError
where
    SyncParent: Fn(&Path) -> DaloResult<()>,
    ExchangePaths: Fn(&Path, &Path) -> rustix::io::Result<()>,
    RestoreOwnership: Fn(&fs::File, TargetOwner) -> rustix::io::Result<()>,
{
    // Do not make a check-then-exchange decision here: an external editor can
    // replace the target between those two operations. Exchange first, then
    // inspect the displaced file. If it is no longer the staged file, retain
    // it for recovery rather than dropping user-authored content.
    if let Err(error) = (operations.exchange_paths)(&temp_path, &snapshot.target) {
        return retain_recovery_path(
            temp_path,
            format!(
                "{original_error}; also failed to restore instruction target `{}`: {}",
                snapshot.target.display(),
                std::io::Error::from(error),
            ),
        );
    }
    if !target_has_identity_and_content(&temp_path, staged_identity, content).unwrap_or(false) {
        return match temp_path.keep() {
            Ok(recovery_path) => DaloError::Io(std::io::Error::other(format!(
                "{original_error}; instruction target changed again and its newer contents were retained at `{}`",
                recovery_path.display()
            ))),
            Err(error) => DaloError::Io(std::io::Error::other(format!(
                "{original_error}; also failed to retain instruction target contents after a concurrent change: {}",
                error.error
            ))),
        };
    }
    match (operations.sync_parent)(parent) {
        Ok(()) => original_error,
        Err(restore_error) => DaloError::Io(std::io::Error::other(format!(
            "{original_error}; also failed to restore instruction target `{}`: {restore_error}",
            snapshot.target.display()
        ))),
    }
}

fn restore_renamed_target<SyncParent, ExchangePaths, RestoreOwnership>(
    snapshot: &TargetSnapshot,
    written_content: &str,
    written_identity: TargetIdentity,
    parent: &Path,
    attributes: Option<&TargetAttributes>,
    operations: &TargetReplacementOperations<'_, SyncParent, ExchangePaths, RestoreOwnership>,
    original_error: DaloError,
) -> DaloError
where
    SyncParent: Fn(&Path) -> DaloResult<()>,
    ExchangePaths: Fn(&Path, &Path) -> rustix::io::Result<()>,
    RestoreOwnership: Fn(&fs::File, TargetOwner) -> rustix::io::Result<()>,
{
    if !target_has_identity_and_content(&snapshot.target, written_identity, written_content)
        .unwrap_or(false)
    {
        return DaloError::Io(std::io::Error::other(format!(
            "{original_error}; instruction target changed during rollback; newer content was left untouched"
        )));
    }
    let Some(original_content) = snapshot.content.as_deref() else {
        return DaloError::Io(std::io::Error::other(format!(
            "{original_error}; instruction target was unexpectedly missing its rollback snapshot"
        )));
    };
    let temp_file = match stage_target_content(
        parent,
        original_content,
        attributes,
        operations.restore_ownership,
    ) {
        Ok(file) => file,
        Err(error) => {
            return DaloError::Io(std::io::Error::other(format!(
                "{original_error}; also failed to stage instruction target rollback: {error}"
            )));
        }
    };
    if !target_has_identity_and_content(&snapshot.target, written_identity, written_content)
        .unwrap_or(false)
    {
        return DaloError::Io(std::io::Error::other(format!(
            "{original_error}; instruction target changed during rollback; newer content was left untouched"
        )));
    }
    if let Err(error) = fs::rename(temp_file.into_temp_path(), &snapshot.target) {
        return DaloError::Io(std::io::Error::other(format!(
            "{original_error}; also failed to restore instruction target `{}`: {error}",
            snapshot.target.display()
        )));
    }
    match (operations.sync_parent)(parent) {
        Ok(()) => original_error,
        Err(restore_error) => DaloError::Io(std::io::Error::other(format!(
            "{original_error}; also failed to restore instruction target `{}`: {restore_error}",
            snapshot.target.display()
        ))),
    }
}

fn restore_new_target_after_sync_failure<SyncParent>(
    snapshot: &TargetSnapshot,
    content: &str,
    staged_identity: TargetIdentity,
    parent: &Path,
    sync_parent: &SyncParent,
    original_error: DaloError,
) -> DaloError
where
    SyncParent: Fn(&Path) -> DaloResult<()>,
{
    // Moving the target to a private same-directory path makes it absent in
    // one pathname operation. Inspect the displaced file afterwards so a
    // concurrent replacement is preserved for recovery, never removed.
    let recovery_file = match NamedTempFile::new_in(parent) {
        Ok(file) => file,
        Err(error) => {
            return DaloError::Io(std::io::Error::other(format!(
                "{original_error}; also failed to prepare removal of instruction target `{}`: {error}",
                snapshot.target.display()
            )));
        }
    };
    let recovery_path = recovery_file.into_temp_path();
    if let Err(restore_error) = fs::rename(&snapshot.target, &recovery_path) {
        return DaloError::Io(std::io::Error::other(format!(
            "{original_error}; also failed to remove instruction target `{}`: {restore_error}",
            snapshot.target.display()
        )));
    }
    if !target_has_identity_and_content(&recovery_path, staged_identity, content).unwrap_or(false) {
        return retain_recovery_path(
            recovery_path,
            format!(
                "{original_error}; instruction target changed again and its newer contents were retained"
            ),
        );
    }
    match sync_parent(parent) {
        Ok(()) => original_error,
        Err(restore_error) => DaloError::Io(std::io::Error::other(format!(
            "{original_error}; also failed to remove instruction target `{}`: {restore_error}",
            snapshot.target.display()
        ))),
    }
}

/// Remove a target created by Dalo only if it still has the expected inode and
/// content. Moving it aside first prevents a concurrent replacement from being
/// unlinked; that replacement is retained at the recovery path instead.
fn remove_target_if_unchanged(
    target: &Path,
    expected_identity: TargetIdentity,
    expected_content: &str,
) -> DaloResult<()> {
    remove_target_if_unchanged_with(
        target,
        expected_identity,
        expected_content,
        || Ok(()),
        sync_target_parent,
    )
}

fn remove_target_if_unchanged_with<BeforeRemove, SyncParent>(
    target: &Path,
    expected_identity: TargetIdentity,
    expected_content: &str,
    before_remove: BeforeRemove,
    sync_parent: SyncParent,
) -> DaloResult<()>
where
    BeforeRemove: FnOnce() -> DaloResult<()>,
    SyncParent: Fn(&Path) -> DaloResult<()>,
{
    let parent = target.parent().ok_or_else(|| DaloError::InvalidArgument {
        reason: format!(
            "instruction target `{}` has no parent directory",
            target.display()
        ),
    })?;
    let recovery_path = NamedTempFile::new_in(parent)?.into_temp_path();
    before_remove()?;
    fs::rename(target, &recovery_path)?;

    // Once the target has been moved aside, every verification failure must be
    // treated as a concurrent replacement. Propagating a read error here would
    // drop `recovery_path` and unlink the only remaining copy of that file.
    let is_dalo_target =
        target_has_identity_and_content(&recovery_path, expected_identity, expected_content)
            .unwrap_or(false);
    let sync_result = sync_parent(parent);
    if !is_dalo_target {
        let message = match sync_result {
            Ok(()) => "instruction target changed during rollback; newer contents were retained"
                .to_owned(),
            Err(error) => format!(
                "instruction target changed during rollback; newer contents were retained after parent sync failed: {error}"
            ),
        };
        return Err(retain_recovery_path(recovery_path, message));
    }
    sync_result
}

fn retain_recovery_path(temp_path: tempfile::TempPath, message: String) -> DaloError {
    match temp_path.keep() {
        Ok(path) => DaloError::Io(std::io::Error::other(format!(
            "{message}; contents were retained at `{}`",
            path.display()
        ))),
        Err(error) => DaloError::Io(std::io::Error::other(format!(
            "{message}; also failed to retain instruction target contents: {}",
            error.error
        ))),
    }
}

fn path_matches_snapshot(path: &Path, snapshot: &TargetSnapshot) -> DaloResult<bool> {
    match fs::metadata(path) {
        Ok(metadata) => {
            let Some(expected) = snapshot.identity else {
                return Ok(false);
            };
            Ok(target_identity(&metadata) == expected
                && read_instruction_file(path)? == snapshot.content.as_deref().unwrap_or_default())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(snapshot.identity.is_none())
        }
        Err(error) => Err(error.into()),
    }
}

fn target_has_identity_and_content(
    target: &Path,
    expected_identity: TargetIdentity,
    expected_content: &str,
) -> DaloResult<bool> {
    match fs::metadata(target) {
        Ok(metadata) => Ok(target_identity(&metadata) == expected_identity
            && read_instruction_file(target)? == expected_content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn target_changed(snapshot: &TargetSnapshot) -> DaloError {
    DaloError::InstructionTargetChanged {
        path: snapshot.target.clone(),
    }
}

fn sync_target_parent(parent: &Path) -> DaloResult<()> {
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

fn restore_target_after_error(
    snapshot: TargetSnapshot,
    written_content: &str,
    written_identity: TargetIdentity,
    original_error: DaloError,
) -> DaloError {
    let target = snapshot.target.clone();
    match restore_target(snapshot, written_content, written_identity) {
        Ok(()) => original_error,
        Err(restore_error) => DaloError::Io(std::io::Error::other(format!(
            "{original_error}; also failed to restore instruction target `{}`: {restore_error}",
            target.display()
        ))),
    }
}

fn restore_target(
    snapshot: TargetSnapshot,
    written_content: &str,
    written_identity: TargetIdentity,
) -> DaloResult<()> {
    let target = snapshot.target.clone();
    match OpenOptions::new().read(true).write(true).open(&target) {
        Ok(file) => (|| -> DaloResult<()> {
            file.lock()?;
            if !target_has_identity_and_content(&target, written_identity, written_content)? {
                return Err(std::io::Error::other(
                    "instruction target changed during rollback; newer content was left untouched",
                )
                .into());
            }
            if let Some(content) = snapshot.content {
                let written_snapshot = TargetSnapshot {
                    target: target.clone(),
                    content: Some(written_content.to_owned()),
                    identity: Some(written_identity),
                };
                replace_target_if_unchanged(
                    &written_snapshot,
                    &content,
                    Some(target_attributes(&file.metadata()?)),
                )
            } else {
                drop(file);
                remove_target_if_unchanged(&target, written_identity, written_content)
            }
        })(),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound && snapshot.content.is_none() =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn writable_target_path(target: &Path) -> DaloResult<PathBuf> {
    match fs::symlink_metadata(target) {
        Ok(metadata) if metadata.file_type().is_symlink() => Ok(fs::canonicalize(target)?),
        Ok(_) => Ok(target.to_path_buf()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(target.to_path_buf()),
        Err(error) => Err(error.into()),
    }
}

/// A discovered instruction pack (read-only inventory entry).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredPack {
    /// Pack ID.
    pub id: String,
    /// Source the pack was discovered in.
    pub source_id: String,
    /// Declared version, when present.
    pub version: Option<String>,
    /// Declared topics/tags.
    pub topics: Vec<String>,
    /// Whether the pack is currently enabled (active in the user lock).
    pub enabled: bool,
}

impl DiscoveredPack {
    /// Source-qualified pack ref.
    #[must_use]
    pub fn pack_ref(&self) -> String {
        format!("{}:{}", self.source_id, self.id)
    }
}

/// A topic overlap between two active instruction packs (advisory).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TopicOverlap {
    /// The two overlapping pack refs.
    pub packs: [String; 2],
    /// The topics they share.
    pub topics: Vec<String>,
}

/// Discover instruction packs across the local store and configured sources.
///
/// Read-only: never materializes a pack. A pack is `enabled` when an active lock
/// entry matches its source and ID.
#[must_use]
pub fn discover_packs(
    paths: &StorePaths,
    sources: &[SourceConfig],
    active: &[LockedInstructionPack],
) -> Vec<DiscoveredPack> {
    let enabled: BTreeSet<(&str, &str)> = active
        .iter()
        .map(|entry| (entry.source_id.as_str(), entry.pack_id.as_str()))
        .collect();
    let mut packs = Vec::new();
    scan_pack_dir(&paths.local_instructions_dir, "local", &enabled, &mut packs);
    for source in sources {
        // The local source's instructions dir is the one scanned above; skip it so
        // local packs are not counted twice.
        if source.kind == SourceKind::Local {
            continue;
        }
        let Ok(source_root) =
            crate::source::scoped_source_root(&source.path, source.subpath.as_deref())
        else {
            continue;
        };
        scan_pack_dir(
            &source_root.join("instructions"),
            &source.id,
            &enabled,
            &mut packs,
        );
    }
    packs.sort_by(|left, right| {
        left.source_id
            .cmp(&right.source_id)
            .then_with(|| left.id.cmp(&right.id))
    });
    packs
}

fn scan_pack_dir(
    dir: &Path,
    source_id: &str,
    enabled: &BTreeSet<(&str, &str)>,
    out: &mut Vec<DiscoveredPack>,
) {
    let Ok(directory) = open_pack_directory(dir) else {
        return;
    };
    let Ok(entries) = Dir::read_from(&directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .ok()
            .and_then(|name| name.strip_suffix(".md"))
        else {
            continue;
        };
        let Ok(body) = read_pack(&directory, id) else {
            continue;
        };
        out.push(DiscoveredPack {
            id: id.to_owned(),
            source_id: source_id.to_owned(),
            version: parse_version(&body),
            topics: parse_topics(&body),
            enabled: enabled.contains(&(source_id, id)),
        });
    }
}

/// Optional `topics:`/`tags:` line in the pack's leading lines (comma-separated).
fn parse_topics(body: &str) -> Vec<String> {
    body.lines()
        .take(8)
        .find_map(|line| {
            let trimmed = line.trim();
            trimmed
                .strip_prefix("topics:")
                .or_else(|| trimmed.strip_prefix("tags:"))
        })
        .map(|value| {
            value
                .split(',')
                .map(|topic| topic.trim().to_owned())
                .filter(|topic| !topic.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Detect declared-topic overlaps among active packs. Advisory only: overlaps
/// never block materialization.
#[must_use]
pub fn topic_overlaps(active: &[DiscoveredPack]) -> Vec<TopicOverlap> {
    let mut overlaps = Vec::new();
    for (index, left) in active.iter().enumerate() {
        for right in active.iter().skip(index + 1) {
            let mut shared: Vec<String> = left
                .topics
                .iter()
                .filter(|topic| right.topics.contains(topic))
                .cloned()
                .collect();
            if !shared.is_empty() {
                shared.sort();
                shared.dedup();
                overlaps.push(TopicOverlap {
                    packs: [left.pack_ref(), right.pack_ref()],
                    topics: shared,
                });
            }
        }
    }
    overlaps
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;
    use proptest::prelude::*;

    const PACK: &str = "house-style";

    #[test]
    fn render_block_should_append_when_absent_and_be_idempotent() {
        let original = "# Project\n\nNotes.\n";
        let once = render_block(original, PACK, "Use tabs.").expect("render should succeed");
        assert!(has_block(&once, PACK));
        assert!(once.starts_with("# Project\n\nNotes.\n"));
        // A second render with the same body changes nothing.
        let twice = render_block(&once, PACK, "Use tabs.").expect("render should succeed");
        assert_eq!(once, twice);
    }

    #[test]
    fn render_block_should_preserve_crlf_line_endings() {
        let original = "# Project\r\n\r\nNotes.\r\n";
        let rendered =
            render_block(original, PACK, "Use tabs.\nSecond line.").expect("render should succeed");

        assert!(rendered.contains("<!-- dalo:start house-style -->\r\n"));
        assert!(rendered.contains("Use tabs.\r\nSecond line."));
        assert!(!rendered.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn render_block_should_only_touch_bytes_inside_markers() {
        let original = "TOP CONTENT\n\n<!-- dalo:start house-style -->\nold\n<!-- dalo:end house-style -->\n\nBOTTOM CONTENT\n";
        let updated = render_block(original, PACK, "new body").expect("render should succeed");
        // Everything outside the block is byte-identical.
        assert!(updated.starts_with("TOP CONTENT\n\n"));
        assert!(updated.ends_with("\n\nBOTTOM CONTENT\n"));
        assert!(updated.contains("new body"));
        assert!(!updated.contains("old"));
    }

    proptest! {
        #[test]
        fn render_block_should_preserve_surrounding_text_and_stay_idempotent(
            prefix in "[A-Za-z0-9 ._\\n-]{0,80}",
            body in "[A-Za-z0-9 ._\\n-]{0,80}",
            suffix in "[A-Za-z0-9 ._\\n-]{0,80}",
        ) {
            // Markers sit on lines of their own, as Dalo renders them.
            let original = format!(
                "{}\n{}\nold body\n{}\n{}",
                prefix,
                start_marker(PACK),
                end_marker(PACK),
                suffix
            );

            let rendered = render_block(&original, PACK, &body).expect("render should succeed");
            prop_assert!(rendered.starts_with(&prefix));
            prop_assert!(rendered.ends_with(&suffix));
            prop_assert_eq!(
                render_block(&rendered, PACK, &body).expect("rerender should succeed"),
                rendered
            );
        }
    }

    #[test]
    fn find_block_should_refuse_ambiguous_boundaries() {
        let block = render_managed_block_with_line_ending("style", "Rule.", "\r\n").unwrap();
        let content = format!("# Mine\r\n\r\n{block}\r\nAfter.\r\n");
        let span = find_block(&content, "style")
            .expect("standalone markers are unambiguous")
            .expect("the block is present");
        assert_eq!(&content[span.0..span.1], block);
        // Indentation around a marker line is still a line of its own.
        let indented = content.replace("<!-- dalo:end style -->", "  <!-- dalo:end style -->\t");
        assert!(find_block(&indented, "style").unwrap().is_some());

        // A damaged end marker, then prose that quotes the real end marker
        // inline: a plain search pairs the start with the quote.
        let damaged = format!(
            "{}Notes.\r\nUse `<!-- dalo:end style -->` to close.\r\n",
            content.replace("<!-- dalo:end style -->", "<!-- dalo:end sty -->")
        );
        let error = find_block(&damaged, "style").unwrap_err().to_string();
        assert!(error.contains("ambiguous"), "{error}");
        assert_eq!(
            remove_block(&damaged, "style").unwrap_err().to_string(),
            error
        );
        assert!(render_block(&damaged, "style", "Rule.").is_err());

        // The quote on a line of its own still leaves the damaged marker
        // inside the span, which no rendered block contains.
        let fenced = format!(
            "{}Notes.\r\n```\r\n<!-- dalo:end style -->\r\n```\r\n",
            content.replace("<!-- dalo:end style -->", "<!-- dalo:end sty -->")
        );
        let error = find_block(&fenced, "style").unwrap_err().to_string();
        assert!(error.contains("ambiguous"), "{error}");

        let shared_line = content.replace(
            "<!-- dalo:start style -->",
            "Intro <!-- dalo:start style -->",
        );
        let error = find_block(&shared_line, "style").unwrap_err().to_string();
        assert!(error.contains("own line"), "{error}");
    }

    #[test]
    fn find_block_should_refuse_damaged_marker_variants_and_fenced_end_markers() {
        let block = render_managed_block("style", "Rule.").unwrap();
        // A damaged end marker that no longer spells `dalo:end `, then personal
        // notes, then the real end marker quoted inside a code fence.
        for damaged in [
            "<!-- dalo:en style -->",
            "<!--dalo:end style -->",
            "<!-- DALO:END style -->",
            "<!-- dalo: end style -->",
            "dalo:end style -->",
            "<!-- dalo:begin style -->",
        ] {
            let content = format!(
                "# Mine\n\n{}\nMy notes.\n```\n<!-- dalo:end style -->\n```\n",
                block.replace("<!-- dalo:end style -->", damaged)
            );
            let error = find_block(&content, "style").unwrap_err().to_string();
            assert!(error.contains("damaged marker"), "{damaged}: {error}");
            assert!(remove_block(&content, "style").is_err(), "{damaged}");
            assert!(
                render_block(&content, "style", "Rule.").is_err(),
                "{damaged}"
            );
        }

        // The end marker deleted outright: the only end marker left sits inside
        // a fence that opened after the start marker and closes after it.
        let content = format!(
            "# Mine\n\n{}\nMy notes.\n~~~~ md\n<!-- dalo:end style -->\n~~~~\nMore notes.\n",
            block.replace("\n<!-- dalo:end style -->", "")
        );
        let error = find_block(&content, "style").unwrap_err().to_string();
        assert!(error.contains("fenced code block"), "{error}");
        assert!(remove_block(&content, "style").is_err());

        // Balanced fences inside the block, and a pack body that ends inside a
        // fence that never closes, are still found.
        for body in ["```\ncode\n```\nAfter.", "Intro.\n```sh\nunclosed"] {
            let content = format!(
                "# Mine\n\n{}\n\nTail.\n",
                render_managed_block("style", body).unwrap()
            );
            assert!(find_block(&content, "style").unwrap().is_some(), "{body}");
        }

        // Prose that mentions Dalo is not marker text.
        assert!(!contains_marker_like_text(
            "Use dalo: the tool. See dalo:entry and <!-- note -->."
        ));
        assert!(validate_body_markers("style", "<!-- dalo:en style -->").is_err());
    }

    #[test]
    fn marker_check_should_accept_prose_that_only_resembles_marker_keywords() {
        // Only a whole marker keyword, or a truncation of one, followed by
        // whitespace, `-->` or the end of the text counts as marker text.
        for prose in [
            "Install `dalo:starter-kit` first.",
            "See dalo:endpoints for the API.",
            "dalo:beginner guides and dalo:started notes",
            "dalo:end-of-life policy",
            "<!-- dalonius --> is a name",
        ] {
            assert!(!contains_marker_like_text(prose), "{prose}");
            let content = format!(
                "# Mine\n\n{}\n",
                render_managed_block("style", prose).expect("prose renders")
            );
            assert!(find_block(&content, "style").unwrap().is_some(), "{prose}");
        }
        for marker in [
            "dalo:start",
            "dalo:sta style",
            "dalo:end -->",
            "dalo:begin\n",
            "<!-- dalo -->",
        ] {
            assert!(contains_marker_like_text(marker), "{marker}");
        }
    }

    #[test]
    fn fence_check_should_not_open_a_fence_on_an_inline_code_span() {
        // A line holding only an inline code span with triple backticks is
        // not a fence opener: the info string of a backtick fence cannot
        // contain backticks. Otherwise the balanced example after it would
        // leave a fence open at the end marker, closed by the later fence.
        assert_eq!(code_fence("```inline```"), None);
        assert_eq!(code_fence("```sh"), Some(('`', 3)));
        assert_eq!(code_fence("~~~ `x`"), Some(('~', 3)));
        let body = "```inline```\n\n```\ncode\n```";
        let content = format!(
            "# Mine\n\n{}\n\nLater example:\n\n```\nmore\n```\n",
            render_managed_block("style", body).expect("body renders")
        );
        assert!(find_block(&content, "style").unwrap().is_some());
    }

    #[test]
    fn fence_check_should_follow_fences_inside_list_items_and_block_quotes() {
        // A fenced example inside a list item opens after the list marker
        // and closes indented like the item's content. Read as plain lines,
        // its indented closer would open a fence that a later example after
        // the block seems to close.
        assert_eq!(code_fence("- ```sh"), Some(('`', 3)));
        assert_eq!(code_fence("12. ~~~~"), Some(('~', 4)));
        assert_eq!(code_fence("> ```"), Some(('`', 3)));
        assert_eq!(code_fence("-```sh"), None);
        assert_eq!(code_fence("    ```"), None);
        for body in [
            "Run checks:\n\n- ```sh\n  cargo test\n  ```",
            "1. Build:\n   ```sh\n   cargo build\n   ```",
            "> ```sh\n> quoted\n> ```",
        ] {
            let content = format!(
                "# Mine\n\n{}\n\nExample:\n\n```sh\necho after\n```\n",
                render_managed_block("style", body).expect("body renders")
            );
            assert!(find_block(&content, "style").unwrap().is_some(), "{body}");
        }
    }

    #[test]
    fn known_render_should_never_be_refused_by_the_fence_heuristic() {
        // A pack body that ends inside an unclosed fence, followed by a fence
        // closer after the block, looks like an end marker moved into a
        // fence. A span that is exactly a known rendering is unambiguous.
        let block = render_managed_block("style", "Intro.\n```sh\nunclosed").unwrap();
        let content = format!("# Mine\n\n{block}\n\n```\n");
        let error = find_block(&content, "style").unwrap_err().to_string();
        assert!(error.contains("fenced code block"), "{error}");
        let span = find_block_known(&content, "style", &|candidate| candidate == block)
            .unwrap()
            .expect("the known rendering is found");
        assert_eq!(&content[span.0..span.1], block);
        assert!(find_block_known(&content, "style", &|_| false).is_err());
        let removed = remove_block_known(&content, "style", &|candidate| candidate == block)
            .expect("the known rendering is removed");
        assert_eq!(removed, "# Mine\n\n```\n");
        // Rendering the same body again is idempotent, never refused.
        assert_eq!(
            render_block(&content, "style", "Intro.\n```sh\nunclosed").unwrap(),
            content
        );
    }

    #[test]
    fn remove_block_should_preserve_surrounding_content() {
        let original = "# Header\n\nIntro.\n";
        let rendered = render_block(original, PACK, "Body.").expect("render should succeed");
        let removed = remove_block(&rendered, PACK).expect("remove should succeed");
        assert!(!has_block(&removed, PACK));
        // The user-owned content survives the round trip.
        assert!(removed.contains("# Header"));
        assert!(removed.contains("Intro."));
        assert!(!removed.contains("dalo:start"));
    }

    #[test]
    fn remove_block_should_keep_content_on_both_sides() {
        let original = "ABOVE\n\n<!-- dalo:start house-style -->\nbody\n<!-- dalo:end house-style -->\n\nBELOW\n";
        let removed = remove_block(original, PACK).expect("remove should succeed");
        assert!(removed.contains("ABOVE"));
        assert!(removed.contains("BELOW"));
        assert!(!removed.contains("dalo:"));
    }

    #[test]
    fn remove_block_should_preserve_crlf_seams() {
        let original = "ABOVE\r\n\r\n<!-- dalo:start house-style -->\r\nbody\r\n<!-- dalo:end house-style -->\r\n\r\nBELOW\r\n";
        let removed = remove_block(original, PACK).expect("remove should succeed");

        assert_eq!(removed, "ABOVE\r\n\r\nBELOW\r\n");
    }

    #[test]
    fn remove_block_should_noop_when_absent() {
        let original = "# Header\n\nNo blocks here.\n";
        assert_eq!(
            remove_block(original, PACK).expect("remove should succeed"),
            original
        );
    }

    #[test]
    fn render_block_should_reject_malformed_markers() {
        let malformed = "# Header\n\n<!-- dalo:start house-style -->\nmissing end\n";
        let error = render_block(malformed, PACK, "Body.").expect_err("render should fail");

        assert!(matches!(error, DaloError::MalformedInstructionBlock { .. }));
    }

    #[test]
    fn render_block_should_reject_duplicate_start_markers() {
        let malformed = format!(
            "# Header\n\n{}\nold\n{}\nsecond\n{}\n",
            start_marker(PACK),
            start_marker(PACK),
            end_marker(PACK)
        );

        let error = render_block(&malformed, PACK, "Body.").expect_err("render should fail");

        assert!(matches!(error, DaloError::MalformedInstructionBlock { .. }));
    }

    #[test]
    fn render_block_should_reject_end_before_start() {
        let malformed = format!(
            "# Header\n\n{}\nold\n{}\n",
            end_marker(PACK),
            start_marker(PACK)
        );

        let error = render_block(&malformed, PACK, "Body.").expect_err("render should fail");

        assert!(matches!(error, DaloError::MalformedInstructionBlock { .. }));
    }

    #[test]
    fn render_block_should_replace_user_edits_inside_managed_block() {
        let rendered = render_block("# Header\n", PACK, "Original body.")
            .expect("initial render should succeed");
        let edited = rendered.replace("Original body.", "User edit inside block.");

        let updated =
            render_block(&edited, PACK, "Original body.").expect("rerender should succeed");

        assert_eq!(updated, rendered);
        assert!(!updated.contains("User edit inside block."));
    }

    #[test]
    fn render_block_should_handle_existing_block_at_eof_without_trailing_newline() {
        let content = format!("{}\nOld body\n{}", start_marker(PACK), end_marker(PACK));

        let updated = render_block(&content, PACK, "New body").expect("render should succeed");

        assert_eq!(updated, render_managed_block(PACK, "New body").unwrap());
    }

    #[test]
    fn render_block_should_reject_same_id_marker_in_body() {
        let body = format!("Do not emit this marker:\n{}\n", end_marker(PACK));

        let error = render_block("# Header\n", PACK, &body).expect_err("render should fail");

        assert_body_marker_error(error, PACK);
    }

    #[test]
    fn render_block_should_reject_different_id_marker_in_body() {
        let body = format!(
            "Example for another pack:\n{}\n",
            start_marker("other-pack")
        );

        let error = render_block("# Header\n", PACK, &body).expect_err("render should fail");

        assert_body_marker_error(error, PACK);
    }

    #[test]
    fn enable_pack_should_reject_marker_body_without_rewriting_target() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp.path().join("store");
        let target = temp.path().join("AGENTS.md");
        store::init_store(store_root.clone(), false).expect("store should be initialized");
        let paths = StorePaths::new(store_root);
        fs::write(
            paths.local_instructions_dir.join(format!("{PACK}.md")),
            format!("Before\n{}\nAfter\n", start_marker("other-pack")),
        )
        .expect("pack should be written");
        fs::write(&target, "user-owned content\n").expect("target should be seeded");

        let error = enable_pack(&paths, PACK, &target, false).expect_err("enable should fail");

        assert_body_marker_error(error, PACK);
        assert_eq!(
            fs::read_to_string(&target).expect("target should be readable"),
            "user-owned content\n"
        );
        let lock = store::read_user_lock(&paths).expect("lock should be readable");
        assert!(lock.active_instruction_packs.is_empty());
    }

    #[test]
    fn adoption_failure_should_restore_target_and_preserve_concurrent_edits() {
        for concurrent_edit in ["none", "pack", "target"] {
            let temp = tempfile::tempdir().unwrap();
            let paths = StorePaths::new(temp.path().join("store"));
            store::init_store(paths.root.clone(), false).unwrap();
            let repo = temp.path().join("team");
            fs::create_dir_all(repo.join("instructions")).unwrap();
            fs::write(repo.join("instructions/style.md"), "Team body\n").unwrap();
            git::init_repo(&repo).unwrap();
            let output = std::process::Command::new("git")
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_CONFIG_COUNT")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .args(["add", "."])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let output = std::process::Command::new("git")
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_CONFIG_COUNT")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-qm",
                    "test: source fixture",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            crate::source::add_team_source(&paths, "team", repo.to_str().unwrap(), None, false)
                .unwrap();
            let target = temp.path().join("AGENTS.md");
            enable_pack(&paths, "team:style", &target, false).unwrap();
            let edited = fs::read_to_string(&target)
                .unwrap()
                .replace("Team body", "Local body");
            fs::write(&target, &edited).unwrap();
            let before_lock = fs::read(&paths.lock_file).unwrap();
            let local_path = paths.local_instructions_dir.join("style.md");
            let error = adopt_pack_with_lock_writer(&paths, "team:style", None, false, |_, _| {
                match concurrent_edit {
                    "pack" => fs::write(&local_path, "Newer local content").unwrap(),
                    "target" => fs::write(&target, "Newer target content").unwrap(),
                    _ => {}
                }
                Err(DaloError::Io(std::io::Error::other("lock write failed")))
            })
            .unwrap_err();
            assert!(error.to_string().contains("lock write failed"));
            assert_eq!(fs::read(&paths.lock_file).unwrap(), before_lock);
            match concurrent_edit {
                "none" => {
                    assert_eq!(fs::read_to_string(&target).unwrap(), edited);
                    assert!(!local_path.exists());
                }
                "pack" => {
                    assert_eq!(fs::read_to_string(&target).unwrap(), edited);
                    assert_eq!(
                        fs::read_to_string(&local_path).unwrap(),
                        "Newer local content"
                    );
                }
                "target" => {
                    assert_eq!(fs::read_to_string(&target).unwrap(), "Newer target content");
                    assert!(
                        fs::read_to_string(&local_path)
                            .unwrap()
                            .contains("Local body")
                    );
                    assert!(error.to_string().contains("retained"));
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn enable_pack_should_restore_target_when_lock_write_fails() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp.path().join("store");
        let target = temp.path().join("AGENTS.md");
        store::init_store(store_root.clone(), false).expect("store should be initialized");
        let paths = StorePaths::new(store_root);
        fs::write(
            paths.local_instructions_dir.join(format!("{PACK}.md")),
            "Body\n",
        )
        .expect("pack should be written");
        fs::write(&target, "user-owned content\n").expect("target should be seeded");

        let error = enable_pack_with_lock_writer(&paths, PACK, &target, &[], false, |_, _| {
            Err(DaloError::Io(std::io::Error::other("lock write failed")))
        })
        .expect_err("lock write failure should fail enable");

        assert!(matches!(error, DaloError::Io(_)));
        assert_eq!(
            fs::read_to_string(&target).expect("target should be readable"),
            "user-owned content\n"
        );
        assert!(
            store::read_user_lock(&paths)
                .expect("lock should be readable")
                .active_instruction_packs
                .is_empty()
        );
    }

    #[test]
    fn enable_pack_should_atomically_replace_only_the_managed_block() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp.path().join("store");
        let target = temp.path().join("AGENTS.md");
        store::init_store(store_root.clone(), false).expect("store should be initialized");
        let paths = StorePaths::new(store_root);
        fs::write(
            paths.local_instructions_dir.join(format!("{PACK}.md")),
            "new managed instructions\n",
        )
        .expect("pack should be written");
        let marker = marker_id("local", PACK);
        let original = format!(
            "# User heading\n\n{}\nold managed instructions\n{}\n\nUser footer\n",
            start_marker(&marker),
            end_marker(&marker)
        );
        fs::write(&target, &original).expect("target should be seeded");
        let before_inode = fs::metadata(&target)
            .expect("target metadata should be readable")
            .ino();

        enable_pack(&paths, PACK, &target, false).expect("pack should enable");

        let updated = fs::read_to_string(&target).expect("target should be readable");
        assert_eq!(
            updated,
            render_block(&original, &marker, "new managed instructions\n")
                .expect("render should succeed")
        );
        assert!(updated.starts_with("# User heading\n\n"));
        assert!(updated.ends_with("\n\nUser footer\n"));
        assert_ne!(
            before_inode,
            fs::metadata(&target)
                .expect("target metadata should be readable")
                .ino()
        );
    }

    #[test]
    fn disable_pack_should_restore_target_when_lock_write_fails() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp.path().join("store");
        let target = temp.path().join("AGENTS.md");
        store::init_store(store_root.clone(), false).expect("store should be initialized");
        let paths = StorePaths::new(store_root);
        fs::write(
            paths.local_instructions_dir.join(format!("{PACK}.md")),
            "Body\n",
        )
        .expect("pack should be written");
        enable_pack(&paths, PACK, &target, false).expect("pack should enable");
        let before = fs::read_to_string(&target).expect("target should be readable");

        let error = disable_pack_with_lock_writer(&paths, PACK, &target, false, |_, _| {
            Err(DaloError::Io(std::io::Error::other("lock write failed")))
        })
        .expect_err("lock write failure should fail disable");

        assert!(matches!(error, DaloError::Io(_)));
        assert_eq!(fs::read_to_string(&target).unwrap(), before);
        assert_eq!(
            store::read_user_lock(&paths)
                .expect("lock should be readable")
                .active_instruction_packs
                .len(),
            1
        );
    }

    #[test]
    fn global_pack_removal_rollback_should_restore_the_file_and_lock() {
        // `target unlink` removes a target's blocks and lock entries before it
        // writes state.toml and config.toml; if one of those fails, the
        // rollback puts the instruction file and lock.toml back byte for byte.
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp.path().join("store");
        let target = temp.path().join("AGENTS.md");
        store::init_store(store_root.clone(), false).expect("store should be initialized");
        let paths = StorePaths::new(store_root);
        fs::write(
            paths.local_instructions_dir.join(format!("{PACK}.md")),
            "Body\n",
        )
        .expect("pack should be written");
        fs::write(&target, "Mine.\n").expect("target should be seeded");
        enable_pack_with_logical_targets(&paths, PACK, &target, &["codex".to_owned()], false)
            .expect("pack should enable");
        let file_before = fs::read(&target).unwrap();
        let lock_before = fs::read(&paths.lock_file).unwrap();

        let removal = remove_global_packs_from_target(
            &paths,
            &[PACK.to_owned()],
            "codex",
            &target,
            &[],
            false,
        )
        .expect("blocks should be removed");
        assert_eq!(removal.operations.len(), 1);
        assert_eq!(fs::read_to_string(&target).unwrap(), "Mine.\n");
        assert_ne!(fs::read(&paths.lock_file).unwrap(), lock_before);

        removal
            .rollback
            .expect("a real run returns a rollback")
            .restore()
            .expect("rollback should restore");
        assert_eq!(fs::read(&target).unwrap(), file_before);
        assert_eq!(fs::read(&paths.lock_file).unwrap(), lock_before);
    }

    #[test]
    fn disable_pack_should_remove_lock_and_leave_malformed_target_untouched() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let store_root = temp.path().join("store");
        let target = temp.path().join("AGENTS.md");
        store::init_store(store_root.clone(), false).expect("store should be initialized");
        let paths = StorePaths::new(store_root);
        fs::write(
            paths.local_instructions_dir.join(format!("{PACK}.md")),
            "Body\n",
        )
        .expect("pack should be written");
        fs::write(&target, "user-owned content\n").expect("target should be seeded");
        enable_pack(&paths, PACK, &target, false).expect("pack should enable");

        let malformed = format!(
            "user-owned content\n\n{}\nmissing end\n",
            start_marker(PACK)
        );
        fs::write(&target, &malformed).expect("malformed target should be written");

        let report = disable_pack(&paths, PACK, &target, false)
            .expect("disable should recover the malformed block lock");

        assert_eq!(report.action, "disabled");
        assert!(
            report
                .warning
                .as_deref()
                .is_some_and(|warning| warning.contains("target left untouched"))
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), malformed);
        assert!(
            store::read_user_lock(&paths)
                .unwrap()
                .active_instruction_packs
                .is_empty()
        );
    }

    #[test]
    fn instruction_rollback_should_report_restore_failure() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let occupied_target = temp.path().join("AGENTS.md");
        fs::create_dir(&occupied_target).expect("target directory should be created");
        let snapshot = TargetSnapshot {
            target: occupied_target.clone(),
            content: Some("previous content\n".to_owned()),
            identity: Some(TargetIdentity {
                device: 0,
                inode: 0,
            }),
        };

        let error = restore_target_after_error(
            snapshot,
            "new content",
            TargetIdentity {
                device: 0,
                inode: 0,
            },
            DaloError::Io(std::io::Error::other("lock write failed")),
        );
        let message = error.to_string();

        assert!(message.contains("lock write failed"));
        assert!(message.contains("also failed to restore instruction target"));
        assert!(message.contains(&occupied_target.display().to_string()));
    }

    #[test]
    fn instruction_refresh_rollback_should_restore_written_targets() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let mut prepared = vec![PreparedInstructionMutation {
            logical_targets: Vec::new(),
            target: target.clone(),
            snapshot,
            rendered: Some("after\n".to_owned()),
            action: "refreshed".to_owned(),
            warning: None,
        }];
        let written = apply_prepared_target_writes(&mut prepared)
            .expect("instruction refresh should be written");
        let rollback = InstructionRefreshRollback {
            prepared,
            written,
            _target_locks: Vec::new(),
        };

        rollback.restore().expect("rollback should restore target");

        assert_eq!(fs::read_to_string(target).unwrap(), "before\n");
    }

    #[test]
    fn batch_write_should_roll_back_earlier_targets_after_a_later_concurrent_edit() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let first = temp.path().join("AGENTS.md");
        let second = temp.path().join("CLAUDE.md");
        fs::write(&first, "first before\n").expect("first target should be seeded");
        fs::write(&second, "second before\n").expect("second target should be seeded");
        let first_snapshot = target_snapshot(&first).expect("first snapshot should be readable");
        let second_snapshot = target_snapshot(&second).expect("second snapshot should be readable");
        fs::write(&second, "external edit\n").expect("second target should be edited");
        let mut prepared = vec![
            PreparedInstructionMutation {
                logical_targets: vec!["codex".to_owned()],
                target: first.clone(),
                snapshot: first_snapshot,
                rendered: Some("first after\n".to_owned()),
                action: "enabled".to_owned(),
                warning: None,
            },
            PreparedInstructionMutation {
                logical_targets: vec!["claude".to_owned()],
                target: second.clone(),
                snapshot: second_snapshot,
                rendered: Some("second after\n".to_owned()),
                action: "enabled".to_owned(),
                warning: None,
            },
        ];

        let error = apply_prepared_target_writes(&mut prepared)
            .expect_err("concurrent edit should fail the batch");

        assert!(matches!(error, DaloError::InstructionTargetChanged { .. }));
        assert_eq!(fs::read_to_string(first).unwrap(), "first before\n");
        assert_eq!(fs::read_to_string(second).unwrap(), "external edit\n");
    }

    #[test]
    fn write_target_if_unchanged_should_preserve_external_edit() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        fs::write(&target, "external edit\n").expect("target should be edited");

        let error = write_target_if_unchanged(&snapshot, "dalo output\n")
            .expect_err("external edit should block replacement");
        assert!(matches!(error, DaloError::InstructionTargetChanged { .. }));
        assert_eq!(fs::read_to_string(&target).unwrap(), "external edit\n");
    }

    #[test]
    fn write_target_if_unchanged_should_reject_replaced_file() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        fs::write(&replacement, "external edit\n").expect("replacement should be written");
        fs::rename(&replacement, &target).expect("replacement should be installed");

        let error = write_target_if_unchanged(&snapshot, "dalo output\n")
            .expect_err("replaced target should block replacement");
        assert!(matches!(error, DaloError::InstructionTargetChanged { .. }));
        assert_eq!(fs::read_to_string(&target).unwrap(), "external edit\n");
    }

    #[test]
    fn replacement_should_restore_a_pathname_change_that_races_the_swap() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        fs::write(&replacement, "external edit\n").expect("replacement should be written");

        let error = replace_target_if_unchanged_with(
            &snapshot,
            "dalo output\n",
            None,
            || {
                fs::rename(&replacement, &target)?;
                Ok(())
            },
            sync_target_parent,
        )
        .expect_err("pathname change should block replacement");

        assert!(matches!(error, DaloError::InstructionTargetChanged { .. }));
        assert_eq!(fs::read_to_string(&target).unwrap(), "external edit\n");
        assert_eq!(
            fs::read_dir(temp.path())
                .expect("parent directory should be readable")
                .count(),
            1
        );
    }

    #[test]
    fn replacement_should_restore_the_target_when_directory_sync_fails() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let sync_calls = Cell::new(0);

        let error = replace_target_if_unchanged_with(
            &snapshot,
            "dalo output\n",
            None,
            || Ok(()),
            |parent| {
                if sync_calls.replace(1) == 0 {
                    Err(DaloError::Io(std::io::Error::other(
                        "directory sync failed",
                    )))
                } else {
                    sync_target_parent(parent)
                }
            },
        )
        .expect_err("directory sync failure should fail replacement");

        assert!(error.to_string().contains("directory sync failed"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "before\n");
    }

    #[test]
    fn replacement_should_retain_an_edit_that_races_sync_failure_rollback() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let sync_calls = Cell::new(0);

        let error = replace_target_if_unchanged_with(
            &snapshot,
            "dalo output\n",
            None,
            || Ok(()),
            |_| {
                if sync_calls.replace(1) == 0 {
                    fs::write(&replacement, "external edit\n")?;
                    fs::rename(&replacement, &target)?;
                    Err(DaloError::Io(std::io::Error::other(
                        "directory sync failed",
                    )))
                } else {
                    Ok(())
                }
            },
        )
        .expect_err("directory sync failure should fail replacement");

        assert!(error.to_string().contains("directory sync failed"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "before\n");
        assert!(
            fs::read_dir(temp.path())
                .expect("parent directory should be readable")
                .filter_map(Result::ok)
                .any(|entry| fs::read_to_string(entry.path()).ok().as_deref()
                    == Some("external edit\n"))
        );
    }

    #[test]
    fn replacement_should_retain_the_displaced_file_when_rollback_exchange_fails() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let sync_calls = Cell::new(0);

        let error = replace_target_if_unchanged_with(
            &snapshot,
            "dalo output\n",
            None,
            || Ok(()),
            |_| {
                if sync_calls.replace(1) == 0 {
                    fs::remove_file(&target)?;
                    Err(DaloError::Io(std::io::Error::other(
                        "directory sync failed",
                    )))
                } else {
                    Ok(())
                }
            },
        )
        .expect_err("directory sync failure should fail replacement");

        assert!(error.to_string().contains("directory sync failed"));
        assert!(!target.exists());
        assert!(
            fs::read_dir(temp.path())
                .expect("parent directory should be readable")
                .filter_map(Result::ok)
                .any(|entry| fs::read_to_string(entry.path()).ok().as_deref() == Some("before\n"))
        );
    }

    #[test]
    fn missing_target_replacement_should_remove_the_new_file_when_directory_sync_fails() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let sync_calls = Cell::new(0);

        let error = replace_target_if_unchanged_with(
            &snapshot,
            "dalo output\n",
            None,
            || Ok(()),
            |parent| {
                if sync_calls.replace(1) == 0 {
                    Err(DaloError::Io(std::io::Error::other(
                        "directory sync failed",
                    )))
                } else {
                    sync_target_parent(parent)
                }
            },
        )
        .expect_err("directory sync failure should fail replacement");

        assert!(error.to_string().contains("directory sync failed"));
        assert!(!target.exists());
    }

    #[test]
    fn missing_target_replacement_should_retain_an_edit_that_races_rollback() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let sync_calls = Cell::new(0);

        let error = replace_target_if_unchanged_with(
            &snapshot,
            "dalo output\n",
            None,
            || Ok(()),
            |_| {
                if sync_calls.replace(1) == 0 {
                    fs::write(&replacement, "external edit\n")?;
                    fs::rename(&replacement, &target)?;
                    Err(DaloError::Io(std::io::Error::other(
                        "directory sync failed",
                    )))
                } else {
                    Ok(())
                }
            },
        )
        .expect_err("directory sync failure should fail replacement");

        assert!(error.to_string().contains("directory sync failed"));
        assert!(!target.exists());
        assert!(
            fs::read_dir(temp.path())
                .expect("parent directory should be readable")
                .filter_map(Result::ok)
                .any(|entry| fs::read_to_string(entry.path()).ok().as_deref()
                    == Some("external edit\n"))
        );
    }

    #[test]
    fn missing_target_replacement_should_retain_an_edit_when_rollback_sync_fails() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let sync_calls = Cell::new(0);

        let error = replace_target_if_unchanged_with(
            &snapshot,
            "dalo output\n",
            None,
            || Ok(()),
            |_| {
                if sync_calls.replace(1) == 0 {
                    fs::write(&replacement, "external edit\n")?;
                    fs::rename(&replacement, &target)?;
                }
                Err(DaloError::Io(std::io::Error::other(
                    "directory sync failed",
                )))
            },
        )
        .expect_err("directory sync failure should fail replacement");

        assert!(error.to_string().contains("directory sync failed"));
        assert!(!target.exists());
        assert!(
            fs::read_dir(temp.path())
                .expect("parent directory should be readable")
                .filter_map(Result::ok)
                .any(|entry| fs::read_to_string(entry.path()).ok().as_deref()
                    == Some("external edit\n"))
        );
    }

    #[test]
    fn write_target_if_unchanged_should_reject_a_removed_file() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        fs::remove_file(&target).expect("target should be removed");

        let error = write_target_if_unchanged(&snapshot, "dalo output\n")
            .expect_err("removed target should block replacement");

        assert!(matches!(error, DaloError::InstructionTargetChanged { .. }));
        assert!(!target.exists());
    }

    #[test]
    fn rollback_should_not_restore_over_newer_external_content() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let written_identity = write_target_if_unchanged(&snapshot, "dalo output\n")
            .expect("dalo output should be written");
        fs::write(&target, "newer external edit\n").expect("target should be edited");

        let error = restore_target_after_error(
            snapshot,
            "dalo output\n",
            written_identity,
            DaloError::Io(std::io::Error::other("lock write failed")),
        );

        assert!(
            error
                .to_string()
                .contains("newer content was left untouched")
        );
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "newer external edit\n"
        );
    }

    #[test]
    fn rollback_should_not_restore_over_replaced_file_with_same_content() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let written_identity = write_target_if_unchanged(&snapshot, "dalo output\n")
            .expect("dalo output should be written");
        fs::write(&replacement, "dalo output\n").expect("replacement should be written");
        fs::rename(&replacement, &target).expect("replacement should be installed");

        let error = restore_target_after_error(
            snapshot,
            "dalo output\n",
            written_identity,
            DaloError::Io(std::io::Error::other("lock write failed")),
        );

        assert!(
            error
                .to_string()
                .contains("newer content was left untouched")
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "dalo output\n");
    }

    #[test]
    fn rollback_removal_should_retain_an_edit_that_races_rename_aside() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        fs::write(&target, "dalo output\n").expect("target should be seeded");
        let written_identity =
            target_identity(&fs::metadata(&target).expect("target metadata should be readable"));
        fs::write(&replacement, "external edit\n").expect("replacement should be written");

        let error = remove_target_if_unchanged_with(
            &target,
            written_identity,
            "dalo output\n",
            || {
                fs::rename(&replacement, &target)?;
                Ok(())
            },
            sync_target_parent,
        )
        .expect_err("concurrent replacement should not be removed");

        assert!(error.to_string().contains("contents were retained at"));
        assert!(!target.exists());
        assert!(
            fs::read_dir(temp.path())
                .expect("parent directory should be readable")
                .filter_map(Result::ok)
                .any(|entry| fs::read_to_string(entry.path()).ok().as_deref()
                    == Some("external edit\n"))
        );
    }

    #[test]
    fn rollback_removal_should_retain_non_utf8_replacement() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        let replacement = temp.path().join("AGENTS.md.external");
        fs::write(&target, "dalo output\n").expect("target should be seeded");
        let written_identity =
            target_identity(&fs::metadata(&target).expect("target metadata should be readable"));
        let replacement_bytes = [0xff, 0xfe, 0xfd];
        fs::write(&replacement, replacement_bytes).expect("replacement should be written");

        let error = remove_target_if_unchanged_with(
            &target,
            written_identity,
            "dalo output\n",
            || {
                fs::rename(&replacement, &target)?;
                Ok(())
            },
            sync_target_parent,
        )
        .expect_err("non-UTF-8 replacement should be retained");

        assert!(error.to_string().contains("contents were retained at"));
        assert!(!target.exists());
        assert!(
            fs::read_dir(temp.path())
                .expect("parent directory should be readable")
                .filter_map(Result::ok)
                .any(|entry| fs::read(entry.path()).ok().as_deref() == Some(&replacement_bytes))
        );
    }

    #[test]
    fn parse_version_should_read_leading_version_line() {
        assert_eq!(
            parse_version("version: 1.2.0\n\n# Body\n"),
            Some("1.2.0".to_owned())
        );
        assert_eq!(parse_version("# Body only\n"), None);
    }

    #[test]
    fn is_valid_pack_id_should_reject_traversal() {
        assert!(is_valid_pack_id("house-style"));
        assert!(!is_valid_pack_id(".."));
        assert!(!is_valid_pack_id("bad/slash"));
        assert!(!is_valid_pack_id(""));
    }

    #[test]
    fn parse_topics_should_split_comma_separated_tags() {
        assert_eq!(
            parse_topics("topics: review, formatting, git\n\n# Body\n"),
            vec!["review", "formatting", "git"]
        );
        assert_eq!(parse_topics("tags: a,b\n"), vec!["a", "b"]);
        assert!(parse_topics("# No topics\n").is_empty());
    }

    fn discovered(id: &str, source: &str, topics: &[&str], enabled: bool) -> DiscoveredPack {
        DiscoveredPack {
            id: id.to_owned(),
            source_id: source.to_owned(),
            version: None,
            topics: topics.iter().map(|topic| (*topic).to_owned()).collect(),
            enabled,
        }
    }

    #[test]
    fn topic_overlaps_should_name_both_packs_sharing_a_topic() {
        let active = vec![
            discovered("style", "local", &["formatting", "tone"], true),
            discovered("format", "team", &["formatting"], true),
        ];
        let overlaps = topic_overlaps(&active);
        assert_eq!(overlaps.len(), 1);
        assert_eq!(
            overlaps[0].packs,
            ["local:style".to_owned(), "team:format".to_owned()]
        );
        assert_eq!(overlaps[0].topics, vec!["formatting".to_owned()]);
    }

    #[test]
    fn topic_overlaps_should_ignore_disjoint_topics() {
        let active = vec![
            discovered("a", "local", &["security"], true),
            discovered("b", "team", &["formatting"], true),
        ];
        assert!(topic_overlaps(&active).is_empty());
    }

    #[test]
    fn discover_packs_should_find_local_packs_and_mark_enabled() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let paths = StorePaths::new(temp.path().to_path_buf());
        fs::create_dir_all(&paths.local_instructions_dir).expect("dir should be created");
        fs::write(
            paths.local_instructions_dir.join("house.md"),
            "topics: x\n\nBody\n",
        )
        .expect("pack should be written");
        let active = vec![LockedInstructionPack {
            pack_id: "house".to_owned(),
            target: PathBuf::from("/tmp/AGENTS.md"),
            logical_targets: Vec::new(),
            source_id: "local".to_owned(),
            commit: None,
            version: None,
            rendered_block_hash: None,
        }];

        let packs = discover_packs(&paths, &[], &active);
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].id, "house");
        assert!(packs[0].enabled);
        assert_eq!(packs[0].topics, vec!["x".to_owned()]);
    }

    #[test]
    fn read_target_should_treat_missing_file_as_empty_only() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let missing = temp.path().join("AGENTS.md");

        assert_eq!(
            read_target(&missing).expect("missing target should read as empty"),
            ""
        );
    }

    #[test]
    fn write_target_if_unchanged_should_replace_file_via_temp_rename() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "old\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let before_inode = fs::metadata(&target)
            .expect("target metadata should be readable")
            .ino();

        write_target_if_unchanged(&snapshot, "new\n").expect("target should be written");

        assert_eq!(
            fs::read_to_string(&target).expect("target should be readable"),
            "new\n"
        );
        let after_inode = fs::metadata(&target)
            .expect("target metadata should be readable")
            .ino();
        assert_ne!(before_inode, after_inode);
        assert_eq!(
            fs::read_dir(temp.path())
                .expect("parent dir should be readable")
                .count(),
            1
        );
    }

    #[test]
    fn write_target_if_unchanged_should_preserve_existing_permissions() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "old\n").expect("target should be seeded");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644))
            .expect("permissions should be set");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");

        write_target_if_unchanged(&snapshot, "new\n").expect("target should be written");

        let mode = fs::metadata(&target)
            .expect("target metadata should be readable")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o644);
    }

    #[test]
    fn write_target_if_unchanged_should_preserve_existing_owner_and_group() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "old\n").expect("target should be seeded");
        let before = fs::metadata(&target).expect("target metadata should be readable");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");

        write_target_if_unchanged(&snapshot, "new\n").expect("target should be written");

        let after = fs::metadata(&target).expect("target metadata should be readable");
        assert_eq!(after.uid(), before.uid());
        assert_eq!(after.gid(), before.gid());
    }

    #[test]
    fn replacement_should_fall_back_when_exchange_is_unsupported() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "old\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let exchange_calls = Cell::new(0);

        replace_target_if_unchanged_with_file_operations(
            &snapshot,
            "new\n",
            None,
            || Ok(()),
            sync_target_parent,
            |_, _| {
                exchange_calls.set(exchange_calls.get() + 1);
                Err(Errno::INVAL)
            },
            restore_temp_ownership,
        )
        .expect("unsupported exchange should fall back to rename");

        assert_eq!(exchange_calls.get(), 1);
        assert_eq!(fs::read_to_string(target).unwrap(), "new\n");
    }

    #[test]
    fn fallback_replacement_should_reject_a_changed_target() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");

        let error = replace_target_if_unchanged_with_file_operations(
            &snapshot,
            "dalo output\n",
            None,
            || {
                fs::write(&target, "external edit\n")?;
                Ok(())
            },
            sync_target_parent,
            |_, _| Err(Errno::INVAL),
            restore_temp_ownership,
        )
        .expect_err("fallback should reject a changed target");

        assert!(matches!(error, DaloError::InstructionTargetChanged { .. }));
        assert_eq!(fs::read_to_string(target).unwrap(), "external edit\n");
    }

    #[test]
    fn fallback_replacement_should_restore_target_when_directory_sync_fails() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "before\n").expect("target should be seeded");
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let sync_calls = Cell::new(0);

        let error = replace_target_if_unchanged_with_file_operations(
            &snapshot,
            "dalo output\n",
            None,
            || Ok(()),
            |parent| {
                if sync_calls.replace(1) == 0 {
                    Err(DaloError::Io(std::io::Error::other(
                        "directory sync failed",
                    )))
                } else {
                    sync_target_parent(parent)
                }
            },
            |_, _| Err(Errno::NOTSUP),
            restore_temp_ownership,
        )
        .expect_err("directory sync failure should restore fallback replacement");

        assert!(error.to_string().contains("directory sync failed"));
        assert_eq!(fs::read_to_string(target).unwrap(), "before\n");
    }

    #[test]
    fn replacement_should_ignore_eprem_while_restoring_ownership() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "old\n").expect("target should be seeded");
        let metadata = fs::metadata(&target).expect("target metadata should be readable");
        let attributes = target_attributes(&metadata);
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");
        let ownership_calls = Cell::new(0);

        replace_target_if_unchanged_with_file_operations(
            &snapshot,
            "new\n",
            Some(attributes),
            || Ok(()),
            sync_target_parent,
            |_, _| Err(Errno::INVAL),
            |_, _| {
                ownership_calls.set(ownership_calls.get() + 1);
                Err(Errno::PERM)
            },
        )
        .expect("EPERM should not block a writable target replacement");

        assert_eq!(ownership_calls.get(), 1);
        assert_eq!(fs::read_to_string(target).unwrap(), "new\n");
    }

    #[test]
    fn replacement_should_reject_unexpected_ownership_errors_before_mutating() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "old\n").expect("target should be seeded");
        let metadata = fs::metadata(&target).expect("target metadata should be readable");
        let before_identity = target_identity(&metadata);
        let snapshot = target_snapshot(&target).expect("snapshot should be readable");

        let error = replace_target_if_unchanged_with_file_operations(
            &snapshot,
            "new\n",
            Some(target_attributes(&metadata)),
            || Ok(()),
            sync_target_parent,
            |_, _| Err(Errno::INVAL),
            |_, _| Err(Errno::ACCESS),
        )
        .expect_err("unexpected ownership error should block replacement");

        let DaloError::Io(error) = error else {
            panic!("unexpected ownership error should remain an I/O error");
        };
        assert_eq!(error.raw_os_error(), Some(Errno::ACCESS.raw_os_error()));
        assert_eq!(fs::read_to_string(&target).unwrap(), "old\n");
        assert_eq!(
            target_identity(&fs::metadata(&target).expect("target metadata should be readable")),
            before_identity
        );
    }

    #[test]
    fn write_target_if_unchanged_should_write_through_symlinked_target() {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        let canonical_target = temp.path().join("AGENTS.md");
        let symlink_target = temp.path().join("CLAUDE.md");
        fs::write(&canonical_target, "old\n").expect("target should be seeded");
        symlink(&canonical_target, &symlink_target).expect("symlink should be created");
        let snapshot = target_snapshot(&symlink_target).expect("snapshot should be readable");

        write_target_if_unchanged(&snapshot, "new\n").expect("target should be written");

        assert!(
            fs::symlink_metadata(&symlink_target)
                .expect("symlink metadata should be readable")
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(&canonical_target).expect("canonical target should be readable"),
            "new\n"
        );
    }

    fn assert_body_marker_error(error: DaloError, pack_id: &str) {
        let DaloError::MalformedInstructionBlock {
            pack_id: actual,
            reason,
        } = error
        else {
            panic!("expected malformed instruction block error");
        };
        assert_eq!(actual, pack_id);
        assert!(reason.contains("body contains dalo managed-block marker"));
    }

    #[test]
    fn enable_then_disable_round_trips_byte_identically() {
        let original = "# Mine\nkeep me\n";
        let rendered = render_block(original, PACK, "Be nice.").expect("render should succeed");
        let removed = remove_block(&rendered, PACK).expect("remove should succeed");
        assert_eq!(removed, original);

        let crlf_original = "# Mine\r\nkeep me\r\n";
        let crlf_rendered =
            render_block(crlf_original, PACK, "Be nice.").expect("render should succeed");
        let crlf_removed = remove_block(&crlf_rendered, PACK).expect("remove should succeed");
        assert_eq!(crlf_removed, crlf_original);
    }

    #[test]
    fn editing_local_pack_refreshes_cleanly_while_target_tamper_blocks() {
        let temp = tempfile::tempdir().expect("tempdir should exist");
        let store = temp.path().join("store");
        store::init_store(store.clone(), false).expect("store should initialize");
        let paths = StorePaths::new(store);
        let pack_file = paths.local_instructions_dir.join("nice.md");
        fs::create_dir_all(&paths.local_instructions_dir).expect("instructions dir should exist");
        fs::write(&pack_file, "Be nice.\n").expect("pack should write");

        let target = temp.path().join("AGENTS.md");
        fs::write(&target, "# Mine\n").expect("target should write");
        enable_pack(&paths, "nice", &target, false).expect("enable should succeed");

        // Edit the local pack file (not the target file): sync must refresh cleanly.
        fs::write(&pack_file, "Be very nice.\n").expect("pack edit should write");
        let lock = store::read_user_lock(&paths).expect("lock should read");
        let config = store::read_config(&paths).expect("config should read");
        let synced = refresh_active_packs(
            &paths,
            &config.sources,
            &[],
            &lock.active_instruction_packs,
            &BTreeSet::new(),
            false,
        )
        .expect("local pack edit should refresh cleanly");
        assert!(
            fs::read_to_string(&target)
                .unwrap()
                .contains("Be very nice.")
        );
        assert_eq!(synced.operations.len(), 1);
        assert_eq!(synced.operations[0].action, "refreshed");
        let active_after = synced.active_instruction_packs;
        drop(synced.rollback);

        // Tamper directly with the managed block in the target file: sync must fail closed.
        let tampered = fs::read_to_string(&target)
            .unwrap()
            .replace("Be very nice.", "Tampered outside Dalo.");
        fs::write(&target, tampered).expect("tamper should write");
        let err = refresh_active_packs(
            &paths,
            &config.sources,
            &[],
            &active_after,
            &BTreeSet::new(),
            false,
        )
        .expect_err("target tampering must still fail closed");
        assert!(err.to_string().contains("changed outside Dalo"), "{err}");
    }
}
