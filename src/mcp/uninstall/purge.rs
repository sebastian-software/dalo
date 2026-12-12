//! `uninstall --purge`: deletes the known store entries inside the resolved
//! store root, `.lock` last, and then the root when it is empty.
//!
//! Only names in [`KNOWN_ENTRIES`] are touched. An entry that is a symlink
//! is unlinked, never followed, and [`fs::remove_dir_all`] does not follow
//! symlinks inside `local/` either, so nothing outside the store (such as
//! a registered directory source) is deleted. `sources/` holds the
//! per-source records of inherited sources and is deleted: the next sync
//! records each source's current commit again, but until then no source
//! has a hold anchor, so a checkout moved meanwhile is not held. A `local/`
//! that is a Git repository (`local/.git` exists) may hold unpushed work, so it
//! blocks the purge (`local_is_git`) unless `--include-local-repo` is given.
//! A `local` that is a symlink is only unlinked, its target (a Git
//! repository or not) is left as it is: it never blocks the purge, and a
//! warning names the target that stays.
//!
//! Running logins are ended first, so no background process writes into the
//! store afterwards. An entry in `logins/` that dalo mcp did not create
//! refuses the purge up front (`login_state_unsafe`).
//!
//! [`guard`] refuses a store-wide purge (`target-purge-blocked`) while a
//! named target holds selections or records, or while any target (the
//! default ones included) holds permission-rule records: the
//! purge would delete the only record that dalo mcp owns those rules.
//! `uninstall --apply` removes the owned rules first; records that remain,
//! for example behind a refused settings file, keep blocking the purge.

use std::fs;
use std::path::{Path, PathBuf};

use super::BlockReason;
use crate::mcp::config::Harness;
use crate::mcp::error::{Error, Result, TargetError};
use crate::mcp::store::{KNOWN_ENTRIES, StorePaths};
use crate::mcp::target::{Registry, TargetState};

/// The store-wide purge guards. `uninstall` checks them under the store lock
/// (read-only in a preview) before anything is written, so they see the
/// state the purge acts on.
pub(super) fn guard(paths: &StorePaths) -> Result<()> {
    if let Some(release) = crate::mcp::state::load(paths)?.releases.first() {
        return Err(crate::mcp::sync::release::error(
            paths,
            release,
            "purge blocked by pending release",
        ));
    }
    crate::mcp::login::check_all(&paths.logins)?;
    let blocked = || Err(Error::Target(TargetError::PurgeBlocked));
    let registry = Registry::load(paths)?;
    let state = TargetState::load(paths, &registry)?;
    for target in registry.targets.values().filter(|t| t.config_dir.is_some()) {
        if !registry.view(Some(&target.id))?.selections.is_empty()
            || !state.view(Some(&target.id)).is_empty()
        {
            return blocked();
        }
    }
    // Rule records block the purge in every target, the default ones
    // included.
    if registry
        .targets
        .keys()
        .any(|id| !state.view(Some(id)).rules.is_empty())
    {
        return blocked();
    }
    Ok(())
}

/// Named targets that still hold selections or managed records.
pub(super) fn named_targets_with_state(paths: &StorePaths) -> Vec<String> {
    let Ok(registry) = Registry::load(paths) else {
        return Vec::new();
    };
    let Ok(state) = TargetState::load(paths, &registry) else {
        return Vec::new();
    };
    let mut active = Vec::new();
    for target in registry.targets.values().filter(|t| t.config_dir.is_some()) {
        let has_selections = registry
            .view(Some(&target.id))
            .is_ok_and(|view| !view.selections.is_empty());
        let has_records = !state.view(Some(&target.id)).is_empty();
        if has_selections || has_records {
            active.push(target.id.clone());
        }
    }
    active
}

/// The purge of a store, planned or done.
#[derive(Debug, Clone)]
pub struct PurgePlan {
    /// Whether `--purge` was given.
    pub requested: bool,
    /// Whether `--include-local-repo` was given.
    pub include_local_repo: bool,
    /// Whether `local/.git` exists in the target and `local` is a real
    /// directory (a symlinked `local` is only unlinked).
    pub local_is_git: bool,
    /// Whether `local` in the target is a symlink.
    pub local_is_link: bool,
    /// The directory the entries are deleted from: the store root.
    pub target: PathBuf,
    /// The existing known entries, in deletion order.
    pub entries: Vec<PathBuf>,
    /// What blocks the purge, with the harness it is about.
    pub blocked: Vec<(BlockReason, Option<Harness>)>,
    /// Whether the entries were deleted.
    pub deleted: bool,
}

impl PurgePlan {
    /// Plans the purge of the store at `paths`.
    pub fn new(paths: &StorePaths, requested: bool, include_local_repo: bool) -> Self {
        let target = paths.root.clone();
        // `.lock` goes last, while the lock is still held.
        let entries = KNOWN_ENTRIES
            .iter()
            .copied()
            .filter(|name| *name != ".lock")
            .chain([".lock"])
            .map(|name| target.join(name))
            .filter(|path| fs::symlink_metadata(path).is_ok())
            .collect();
        let local = target.join("local");
        let local_is_link =
            fs::symlink_metadata(&local).is_ok_and(|metadata| metadata.file_type().is_symlink());
        // Through a symlinked `local`, `local/.git` would be found in the
        // link's target, which the purge leaves alone.
        let local_is_git = !local_is_link && fs::symlink_metadata(local.join(".git")).is_ok();
        let mut plan = Self {
            requested,
            include_local_repo,
            local_is_git,
            local_is_link,
            target,
            entries,
            blocked: Vec::new(),
            deleted: false,
        };
        if requested && local_is_git && !include_local_repo {
            plan.block(BlockReason::LocalIsGit, None);
        }
        plan
    }

    /// Adds a blocking condition, once.
    pub fn block(&mut self, reason: BlockReason, harness: Option<Harness>) {
        if !self.blocked.contains(&(reason, harness)) {
            self.blocked.push((reason, harness));
        }
    }

    /// The explicit warning for a `local/` that is a Git repository, or a
    /// symlink, when `--purge` was given.
    pub fn local_repo_warning(&self, preview: bool) -> Option<String> {
        let local = self.target.join("local");
        if self.requested && self.local_is_link {
            let target = fs::read_link(&local).map_or_else(
                |_| "its target".to_owned(),
                |target| target.display().to_string(),
            );
            let local = local.display();
            return Some(if preview {
                format!(
                    "{local} is a symlink: --purge would only unlink it and leave {target} as it is"
                )
            } else {
                format!(
                    "{local} is a symlink: --purge only unlinks it and leaves {target} as it is"
                )
            });
        }
        if !(self.requested && self.local_is_git) {
            return None;
        }
        let local = local.display();
        Some(if !self.include_local_repo {
            format!(
                "{local} is a Git repository and may hold unpushed work; --purge deletes it only with --include-local-repo"
            )
        } else if preview {
            format!("--purge would delete the Git repository {local}, including unpushed work")
        } else {
            format!("--purge deletes the Git repository {local}, including unpushed work")
        })
    }

    /// Ends the running logins, deletes the entries, then the store root when
    /// it is empty and not a symlink. Nothing is deleted when a login does
    /// not end.
    pub fn run(&mut self) -> Result<()> {
        crate::mcp::login::end_all(&self.target.join("logins"))?;
        for entry in &self.entries {
            remove(entry)?;
        }
        self.deleted = true;
        // A store with foreign files (or a temporary file of an interrupted
        // write) keeps its directory.
        let _ = fs::remove_dir(&self.target);
        Ok(())
    }
}

fn remove(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).map_err(|error| Error::io("remove", path, &error))?;
    let result = if metadata.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Error::io("remove", path, &error)),
    }
}
