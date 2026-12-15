//! Declarative Dalo 1.x -> 2.0 store migration and global instruction reconciliation.
//!
//! Dalo 2.0 consolidates all irreplaceable declarative intent (sources, linked
//! targets, globally enabled instruction packs, plugin selections) into
//! `config.toml` (schema version 3), alongside `approvals.toml` and `local/`.
//! Derived cache files (`state.toml`, `lock.toml`, target symlinks, managed
//! instruction blocks) can be rebuilt deterministically via `dalo sync`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::config::{CONFIG_VERSION, DECLARATIVE_CONFIG_VERSION};
use crate::error::{DaloError, DaloResult};
use crate::instructions;
use crate::store::{self, StorePaths};
use crate::target::{self, SkippedInstructionTarget};

/// One native global instruction file that will receive a managed block during
/// Dalo 2.0 migration or global instruction reconciliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlannedInstructionDelivery {
    /// Canonical `<source>:<pack>` reference.
    pub pack_ref: String,
    /// Native global instruction file path to update.
    pub target_file: PathBuf,
    /// Linked logical targets sharing this destination.
    pub logical_targets: Vec<String>,
}

/// Non-mutating plan describing what a 1.x -> 2.0 store migration or
/// reconciliation would change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoreV2MigrationPlan {
    /// Whether any schema, target declaration, or global instruction reconciliation is pending.
    pub needs_migration: bool,
    /// Raw on-disk `config.toml` schema version before migration.
    pub config_version_from: u32,
    /// Target `config.toml` schema version after migration.
    pub config_version_to: u32,
    /// Linked target IDs present in `state.toml` that will be declared in `config.toml`.
    pub targets_to_declare: Vec<String>,
    /// Legacy global native-file instruction packs that will be promoted into `config.instructions.global`.
    pub global_instructions_to_promote: Vec<String>,
    /// Concrete native target instruction files that will receive managed blocks.
    pub instruction_deliveries: Vec<PlannedInstructionDelivery>,
    /// Linked targets skipped cleanly because they lack a verified single global instruction file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_targets: Vec<SkippedInstructionTarget>,
    /// Explicit project-file instruction bindings (for example `./AGENTS.md`) left untouched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserved_project_instructions: Vec<PathBuf>,
    /// Backup directory path used when applying the migration.
    pub backup_dir: PathBuf,
}

/// Outcome of previewing or applying a 1.x -> 2.0 store migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoreV2MigrationReport {
    /// Whether changes were persisted to disk.
    pub applied: bool,
    /// Whether this run was a dry-run preview.
    pub dry_run: bool,
    /// Created backup directory path when `applied` is true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_created: Option<PathBuf>,
    /// Detailed migration plan.
    pub plan: StoreV2MigrationPlan,
}

fn canonical_pack_ref(source_id: &str, pack_id: &str) -> String {
    format!("{source_id}:{pack_id}")
}

fn matches_filter(filter: Option<&str>, source_id: &str, pack_id: &str) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    let canonical = canonical_pack_ref(source_id, pack_id);
    filter == canonical || (source_id == "local" && filter == pack_id)
}

fn default_backup_dir(paths: &StorePaths) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    paths.root.join("backup-v1").join(format!("v1-{ts}"))
}

/// Inspect a store and build a non-mutating 1.x -> 2.0 migration / reconciliation plan.
pub fn plan_v2_migration(
    paths: &StorePaths,
    pack_filter: Option<&str>,
) -> DaloResult<StoreV2MigrationPlan> {
    build_plan(paths, pack_filter, false)
}

pub(crate) fn plan_reconciliation(
    paths: &StorePaths,
    pack_filter: Option<&str>,
) -> DaloResult<StoreV2MigrationPlan> {
    build_plan(paths, pack_filter, true)
}

fn build_plan(
    paths: &StorePaths,
    pack_filter: Option<&str>,
    reconcile: bool,
) -> DaloResult<StoreV2MigrationPlan> {
    let backup_dir = default_backup_dir(paths);
    if crate::project::is_project_store(&paths.root)
        || (!reconcile && store::read_raw_config_version(paths)? >= DECLARATIVE_CONFIG_VERSION)
    {
        let current_version = if crate::project::is_project_store(&paths.root) {
            CONFIG_VERSION
        } else {
            store::read_raw_config_version(paths)?
        };
        return Ok(StoreV2MigrationPlan {
            needs_migration: false,
            config_version_from: current_version,
            config_version_to: current_version,
            targets_to_declare: Vec::new(),
            global_instructions_to_promote: Vec::new(),
            instruction_deliveries: Vec::new(),
            skipped_targets: Vec::new(),
            preserved_project_instructions: Vec::new(),
            backup_dir,
        });
    }

    let config_version_from = store::read_raw_config_version(paths)?;
    let config = store::read_config(paths)?;
    let state = store::read_state(paths)?;
    let legacy = config_version_from < DECLARATIVE_CONFIG_VERSION;
    if reconcile && legacy {
        return Err(DaloError::StateError {
            reason: "preview this 1.x store with `dalo --dry-run migrate-v2` and migrate it before reconciling global instructions".into(),
        });
    }
    if !legacy && !paths.lock_file.try_exists()? {
        return Err(DaloError::StateError {
            reason: "lock.toml is missing. Preview `dalo --dry-run sync` and rebuild the lock with `dalo sync` before reconciling instructions".into(),
        });
    }
    let lock = store::read_user_lock(paths)?;

    let declared_target_ids = config
        .targets
        .iter()
        .map(|t| t.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut targets_to_declare = state
        .targets
        .iter()
        .filter(|t| t.enabled && !declared_target_ids.contains(t.id.as_str()))
        .map(|t| t.id.clone())
        .collect::<Vec<_>>();
    targets_to_declare.sort();
    targets_to_declare.dedup();

    let linked = target::resolve_linked_instruction_files(&state.targets)?;
    let declared_global = config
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
        .collect::<BTreeSet<_>>();

    let mut promote = BTreeSet::new();
    let mut preserved_projects = BTreeSet::new();
    for entry in &lock.active_instruction_packs {
        let is_global_target = !entry.logical_targets.is_empty()
            || target::is_known_native_instruction_file(&entry.target);
        if is_global_target {
            if !legacy {
                continue;
            }
            if !matches_filter(pack_filter, &entry.source_id, &entry.pack_id) {
                continue;
            }
            let canonical = canonical_pack_ref(&entry.source_id, &entry.pack_id);
            if !declared_global.contains(&canonical) {
                promote.insert(canonical);
            }
        } else {
            preserved_projects.insert(entry.target.clone());
        }
    }

    let mut all_global_after = declared_global;
    all_global_after.extend(promote.iter().cloned());

    let mut instruction_deliveries = Vec::new();
    for pack_ref in &all_global_after {
        let Some((source_id, pack_id)) = pack_ref.split_once(':') else {
            continue;
        };
        if !matches_filter(pack_filter, source_id, pack_id) {
            continue;
        }
        for dest in &linked.destinations {
            let tracked = lock.active_instruction_packs.iter().find(|entry| {
                entry.source_id == source_id
                    && entry.pack_id == pack_id
                    && instructions::targets_match(entry, &dest.path)
            });
            // Legacy blocks, including manual edits, stay untouched on upgrade.
            // In v3 inspect the actual file even when the lock claims delivery.
            let mut missing = tracked.is_none();
            if !legacy
                && let Some(entry) = tracked
                && let Some(drift) =
                    instructions::instruction_block_drift(paths, &config.sources, entry)
            {
                if drift.kind != instructions::InstructionBlockDriftKind::Missing {
                    return Err(DaloError::StateError {
                        reason: format!(
                            "cannot reconcile `{pack_ref}` in `{}`: {}; review the file and run `dalo status`",
                            dest.path.display(),
                            drift.message
                        ),
                    });
                }
                missing = true;
            }
            if missing {
                instruction_deliveries.push(PlannedInstructionDelivery {
                    pack_ref: pack_ref.clone(),
                    target_file: dest.path.clone(),
                    logical_targets: dest.logical_targets.clone(),
                });
            }
        }
    }
    instruction_deliveries.sort_by(|a, b| {
        a.pack_ref
            .cmp(&b.pack_ref)
            .then_with(|| a.target_file.cmp(&b.target_file))
    });

    let global_instructions_to_promote = promote.into_iter().collect::<Vec<_>>();
    let preserved_project_instructions = preserved_projects.into_iter().collect::<Vec<_>>();
    let needs_migration = config_version_from < DECLARATIVE_CONFIG_VERSION
        || !targets_to_declare.is_empty()
        || !global_instructions_to_promote.is_empty()
        || !instruction_deliveries.is_empty();

    Ok(StoreV2MigrationPlan {
        needs_migration,
        config_version_from,
        config_version_to: CONFIG_VERSION,
        targets_to_declare,
        global_instructions_to_promote,
        instruction_deliveries,
        skipped_targets: linked.skipped_targets,
        preserved_project_instructions,
        backup_dir,
    })
}

fn backup_v1_metadata(paths: &StorePaths, backup_dir: &Path) -> DaloResult<()> {
    let parent = paths.root.join("backup-v1");
    if !parent.try_exists()? {
        crate::store_io::create_private_dir(&parent)?;
    }
    if !fs::symlink_metadata(&parent)?.is_dir() {
        return Err(DaloError::StateError {
            reason: format!(
                "expected a regular backup directory at `{}`",
                parent.display()
            ),
        });
    }
    crate::store_io::create_private_dir(backup_dir)?;
    for (src, name) in [
        (&paths.config_file, "config.toml"),
        (&paths.state_file, "state.toml"),
        (&paths.lock_file, "lock.toml"),
        (&paths.approvals_file, "approvals.toml"),
    ] {
        if src.exists() {
            fs::copy(src, backup_dir.join(name))?;
        }
    }
    Ok(())
}

/// Apply a planned Dalo 1.x -> 2.0 store migration / global instruction reconciliation.
///
/// Always backs up existing store metadata before mutating `config.toml` or
/// rendering managed blocks into linked target instruction files.
pub fn apply_v2_migration(
    paths: &StorePaths,
    pack_filter: Option<&str>,
    dry_run: bool,
) -> DaloResult<StoreV2MigrationReport> {
    let plan = plan_v2_migration(paths, pack_filter)?;
    validate_plan(paths, &plan)?;
    if !plan.needs_migration || dry_run {
        return Ok(StoreV2MigrationReport {
            applied: false,
            dry_run,
            backup_created: None,
            plan,
        });
    }

    apply_plan(paths, plan)
}

pub(crate) fn validate_plan(paths: &StorePaths, plan: &StoreV2MigrationPlan) -> DaloResult<()> {
    for selector in &plan.global_instructions_to_promote {
        if !plan
            .instruction_deliveries
            .iter()
            .any(|d| d.pack_ref == *selector)
        {
            instructions::validate_global_pack(paths, selector)?;
        }
    }
    if !plan.instruction_deliveries.is_empty() {
        instructions::deliver_missing_blocks(paths, &plan.instruction_deliveries, true)?;
    }
    Ok(())
}

pub(crate) fn apply_plan(
    paths: &StorePaths,
    plan: StoreV2MigrationPlan,
) -> DaloResult<StoreV2MigrationReport> {
    commit_plan(paths, plan, store::write_config)
}

fn commit_plan(
    paths: &StorePaths,
    plan: StoreV2MigrationPlan,
    write_config: impl FnOnce(&StorePaths, &crate::config::UserConfig) -> DaloResult<()>,
) -> DaloResult<StoreV2MigrationReport> {
    backup_v1_metadata(paths, &plan.backup_dir)?;

    let state = store::read_state(paths)?;
    let mut config = store::read_config(paths)?;
    config.version = CONFIG_VERSION;
    config.targets = store::configured_targets_from_state(&state);
    for pack_ref in &plan.global_instructions_to_promote {
        if !config.instructions.global.contains(pack_ref) {
            config.instructions.global.push(pack_ref.clone());
        }
    }
    config.instructions.global.sort();
    config.instructions.global.dedup();

    let target_files_to_backup = plan
        .instruction_deliveries
        .iter()
        .map(|d| &d.target_file)
        .collect::<BTreeSet<_>>();
    if !target_files_to_backup.is_empty() {
        let targets_backup_dir = plan.backup_dir.join("targets");
        for (idx, file) in target_files_to_backup.iter().enumerate() {
            if file.is_file() {
                fs::create_dir_all(&targets_backup_dir)?;
                let name = file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "instructions.md".to_owned());
                fs::copy(file, targets_backup_dir.join(format!("{idx:02}-{name}")))?;
            }
        }
    }
    let mut lock = store::read_user_lock(paths)?;
    let result = instructions::deliver_missing_blocks(paths, &plan.instruction_deliveries, false)?;
    for added in result.active_instruction_packs {
        lock.active_instruction_packs.retain(|entry| {
            !(entry.source_id == added.source_id
                && entry.pack_id == added.pack_id
                && instructions::targets_match(entry, &added.target))
        });
        lock.active_instruction_packs.push(added);
    }
    instructions::sort_instruction_lock_entries(&mut lock.active_instruction_packs);
    let commit = (|| {
        if !plan.instruction_deliveries.is_empty() {
            store::write_user_lock(paths, &lock)?;
        }
        if plan.config_version_from < CONFIG_VERSION {
            write_config(paths, &config)?;
        }
        Ok::<_, DaloError>(())
    })();
    if let Err(error) = commit {
        let mut failures = Vec::new();
        if let Some(rollback) = result.rollback
            && let Err(err) = rollback.restore()
        {
            failures.push(err.to_string());
        }
        if !plan.instruction_deliveries.is_empty()
            && let Err(err) =
                restore_metadata(&paths.lock_file, &plan.backup_dir.join("lock.toml"), &lock)
        {
            failures.push(err.to_string());
        }
        if plan.config_version_from < CONFIG_VERSION
            && let Err(err) = restore_metadata(
                &paths.config_file,
                &plan.backup_dir.join("config.toml"),
                &config,
            )
        {
            failures.push(err.to_string());
        }
        if failures.is_empty() {
            return Err(error);
        }
        return Err(DaloError::StateError {
            reason: format!(
                "{error}; rollback failed: {}; backup: {}",
                failures.join(", "),
                plan.backup_dir.display()
            ),
        });
    }

    Ok(StoreV2MigrationReport {
        applied: true,
        dry_run: false,
        backup_created: Some(plan.backup_dir.clone()),
        plan,
    })
}

// A directory sync can fail after the atomic rename. Only undo our own
// rendering, never replace a newer external edit with the backup.
fn restore_metadata(file: &Path, backup: &Path, written: &impl Serialize) -> DaloResult<()> {
    let original = fs::read(backup)?;
    let current = fs::read(file)?;
    if current == original {
        return Ok(());
    }
    if current != toml::to_string_pretty(written)?.as_bytes() {
        return Err(DaloError::StateError {
            reason: format!("{} changed during migration", file.display()),
        });
    }
    crate::store_io::write_atomic(
        file,
        &original,
        None,
        crate::store_io::Persist::Replace,
        |_| Ok(()),
        DaloError::Io,
    )??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_failure_restores_targets_and_metadata_without_reusing_backups() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().join("store"));
        store::init_store(paths.root.clone(), false).unwrap();
        fs::create_dir_all(&paths.local_instructions_dir).unwrap();
        fs::write(paths.local_instructions_dir.join("rules.md"), "Rule").unwrap();
        let mut config = store::read_config(&paths).unwrap();
        config.version = 2;
        store::write_config(&paths, &config).unwrap();
        let before = fs::read(&paths.config_file).unwrap();
        let lock = fs::read(&paths.lock_file).unwrap();
        let file = temp.path().join("AGENTS.md");
        fs::write(&file, "Personal notes").unwrap();
        let mut plan = plan_v2_migration(&paths, None).unwrap();
        plan.instruction_deliveries
            .push(PlannedInstructionDelivery {
                pack_ref: "local:rules".into(),
                target_file: file.clone(),
                logical_targets: vec!["codex".into()],
            });
        let backup = plan.backup_dir.clone();
        let error = commit_plan(&paths, plan, |paths, config| {
            assert!(fs::read_to_string(&file).unwrap().contains("Rule"));
            assert_ne!(fs::read(&paths.lock_file).unwrap(), lock);
            store::write_config(paths, config)?;
            Err(DaloError::Io(std::io::Error::other(
                "simulated directory sync failure",
            )))
        })
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("simulated directory sync failure")
        );
        assert_eq!(fs::read(&paths.config_file).unwrap(), before);
        assert_eq!(fs::read(&paths.lock_file).unwrap(), lock);
        assert_eq!(fs::read_to_string(file).unwrap(), "Personal notes");
        assert!(backup_v1_metadata(&paths, &backup).is_err());
        assert_eq!(fs::read(backup.join("config.toml")).unwrap(), before);
    }
}
