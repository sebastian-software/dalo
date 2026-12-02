//! Writing and removing a skill folder.
//!
//! An install stages every file in a sibling temporary directory
//! (`<skills>/.dalo-mcp-staging.<random>`), writes the receipt last, re-checks
//! the target and renames the staging directory into place. An update first
//! moves the old folder aside into a sibling temporary directory
//! (`<skills>/.dalo-mcp-previous.<random>`), and a removal moves it into
//! `<skills>/.dalo-mcp-removing.<random>` before it deletes it. A folder moved
//! aside is verified again against what it was classified as, and moved
//! back when it differs or when the following step fails. So the target is
//! never a folder without a receipt: it is either absent, the old folder or
//! the complete new one. When moving the old folder back fails, its
//! temporary directory is kept and the error names the folder there; such
//! leftovers are handled by [`super::leftover`].
//!
//! Another dalo mcp run may look at these temporary directories while this one
//! still works in them; [`super::leftover`] leaves a recent one alone. As a
//! second line of defence, a write never recreates a staging directory that
//! vanished, and the staged folder is verified against the bundle's receipt
//! right before it is renamed into place: a staging directory that is gone
//! or changed fails the write (`assistant-target-changed`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::bundle::BundleFile;
use super::receipt::{RECEIPT_FILE, Receipt};
use super::target::{Folder, classify, classify_target};
use crate::assistant_install::{self, InstallError, InstallStep};
use crate::mcp::error::{Error, Result};

/// The name prefix of a staging directory.
pub const STAGING_PREFIX: &str = ".dalo-mcp-staging.";
/// The name prefix of the directory an update moves the old folder into.
pub const PREVIOUS_PREFIX: &str = ".dalo-mcp-previous.";
/// The name prefix of the directory a removal moves the folder into.
pub const REMOVING_PREFIX: &str = ".dalo-mcp-removing.";
/// The name of the moved folder inside a [`PREVIOUS_PREFIX`] or
/// [`REMOVING_PREFIX`] directory.
pub const ASIDE_FOLDER: &str = "folder";

/// A step of a write, for the test seam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A bundle file was written to the staging directory.
    File(&'static str),
    /// The receipt was written to the staging directory.
    Receipt,
    /// Everything is staged; the target is about to be replaced.
    Commit,
    /// The folder is about to be moved aside for a removal.
    Remove,
    /// The folder was moved aside (update or removal); it is about to be
    /// verified again.
    Aside,
    /// The staged folder is about to be renamed into place, after the old
    /// one was moved aside.
    Swap,
    /// The folder moved aside is about to be moved back, after a failure.
    Restore,
    /// The folder moved aside is about to be deleted (removal).
    Delete,
}

/// The test seam: runs at every [`Step`]; an error aborts the write.
pub type Seam<'a> = &'a mut dyn FnMut(&Step) -> io::Result<()>;

/// Writes the bundle to `target`, which was classified as `expected`
/// (`Missing` or `Own`).
///
/// # Errors
///
/// [`Error::Io`] when a step fails; the error of the new classification
/// when the target changed since it was classified. The target is left as
/// it was in both cases, except when moving the old folder back failed:
/// then the error names where the old folder was kept.
pub fn install(
    target: &Path,
    expected: &Folder,
    files: &[BundleFile],
    seam: Seam<'_>,
) -> Result<()> {
    let parent = parent_of(target)?;
    fs::create_dir_all(parent).map_err(|error| Error::io("create directory", parent, &error))?;
    let staging = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(parent)
        .map_err(|error| Error::io("create directory", parent, &error))?;
    let stage = |name: &str, bytes: &[u8]| {
        assistant_install::write_file(staging.path(), name, bytes).map_err(|error| {
            if is_real_dir(staging.path()) {
                Error::io("write", target.join(name), &error)
            } else {
                // Removed under this run's feet (another run's cleanup).
                Error::AssistantTargetChanged {
                    path: target.to_path_buf(),
                }
            }
        })
    };
    for file in files {
        stage(file.path, file.contents.as_bytes())?;
        seam(&Step::File(file.path)).map_err(|error| Error::io("write", target, &error))?;
    }
    let receipt = Receipt::for_bundle(files);
    stage(RECEIPT_FILE, &receipt.to_bytes())?;
    seam(&Step::Receipt).map_err(|error| Error::io("write", target, &error))?;
    seam(&Step::Commit).map_err(|error| Error::io("write", target, &error))?;
    verify_staging(staging.path(), &receipt, target)?;
    recheck(target, expected)?;
    let aside = if matches!(expected, Folder::Missing) {
        None
    } else {
        Some(Aside::new(parent, PREVIOUS_PREFIX)?)
    };
    let result = assistant_install::install(
        staging.path(),
        target,
        aside.as_ref().map(|aside| aside.moved.as_path()),
        |step| match step {
            InstallStep::VerifyBackup(moved) => check_aside(moved, target, expected, seam),
            InstallStep::Backup(from, to) => rename(from, to, target),
            InstallStep::Publish(from, to) => {
                if aside.is_some() {
                    seam(&Step::Swap).map_err(|error| Error::io("rename", target, &error))?;
                }
                rename(from, to, target)
            }
            InstallStep::Restore(from, to) => restore_folder(from, to, seam),
        },
    );
    match result {
        Ok(()) => {
            let _ = staging.keep();
        }
        Err(InstallError::Backup(error) | InstallError::Publish(error)) => return Err(error),
        Err(InstallError::Restore { recovery, .. }) => {
            let aside = aside.expect("rollback requires a backup");
            let _ = aside.dir.keep();
            return Err(recovery);
        }
    }
    sync_dir(parent);
    Ok(())
}

/// Removes `target`, which was classified as `expected` (`Own`).
///
/// # Errors
///
/// As [`install`]. When deleting the folder after it was moved aside
/// fails, the error names the temporary directory that is left.
pub fn remove(target: &Path, expected: &Folder, seam: Seam<'_>) -> Result<()> {
    let parent = parent_of(target)?;
    seam(&Step::Remove).map_err(|error| Error::io("remove", target, &error))?;
    recheck(target, expected)?;
    let aside = Aside::new(parent, REMOVING_PREFIX)?;
    rename(target, &aside.moved, target)?;
    let aside = verify_aside(aside, target, expected, seam)?;
    sync_dir(parent);
    let path = aside.dir.path().to_path_buf();
    if let Err(error) = seam(&Step::Delete) {
        let _ = aside.dir.keep();
        return Err(Error::io("remove", path, &error));
    }
    aside
        .dir
        .close()
        .map_err(|error| Error::io("remove", path, &error))
}

fn parent_of(target: &Path) -> Result<&Path> {
    target.parent().ok_or_else(|| Error::Io {
        operation: "resolve",
        path: target.to_path_buf(),
        kind: io::ErrorKind::InvalidInput,
    })
}

/// Fails unless the staging directory is still a real directory that holds
/// exactly the bundle and its receipt.
fn verify_staging(staging: &Path, receipt: &Receipt, target: &Path) -> Result<()> {
    let complete = is_real_dir(staging)
        && matches!(classify(staging), Folder::Own(found) if found == *receipt);
    if complete {
        Ok(())
    } else {
        Err(Error::AssistantTargetChanged {
            path: target.to_path_buf(),
        })
    }
}

/// Whether `path` is a directory and not a symlink.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// Fails unless the target is still what it was classified as.
fn recheck(target: &Path, expected: &Folder) -> Result<()> {
    let now = classify_target(target);
    if now == *expected {
        Ok(())
    } else {
        Err(changed(now, target))
    }
}

/// The error for a folder that is `now` instead of what it was classified
/// as: another run's work (it appeared, disappeared or is another own
/// folder) is `assistant-target-changed`; an edit is
/// `assistant-target-modified`; anything else is foreign.
fn changed(now: Folder, target: &Path) -> Error {
    let path = target.to_path_buf();
    match now {
        Folder::Missing | Folder::Own(_) => Error::AssistantTargetChanged { path },
        Folder::Modified(_) => Error::AssistantTargetModified { path },
        Folder::Foreign(_) | Folder::DaloLink => Error::AssistantTargetForeign { path },
    }
}

/// A folder moved into a fresh sibling temporary directory, which removes
/// it when dropped.
struct Aside {
    dir: tempfile::TempDir,
    moved: PathBuf,
}

impl Aside {
    fn new(parent: &Path, prefix: &str) -> Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir_in(parent)
            .map_err(|error| Error::io("create directory", parent, &error))?;
        let moved = dir.path().join(ASIDE_FOLDER);
        Ok(Self { dir, moved })
    }
}

fn rename(from: &Path, to: &Path, target: &Path) -> Result<()> {
    assistant_install::rename_noreplace(from, to)
        .map_err(|error| Error::io("rename", target, &error))
}

fn check_aside(moved: &Path, target: &Path, expected: &Folder, seam: Seam<'_>) -> Result<()> {
    seam(&Step::Aside).map_err(|error| Error::io("rename", target, &error))?;
    let now = classify_target(moved);
    if now == *expected {
        Ok(())
    } else {
        Err(changed(now, target))
    }
}

/// Verify the moved folder before removing it. If it changed, restore it
/// or retain the temporary directory and report its path.
fn verify_aside(aside: Aside, target: &Path, expected: &Folder, seam: Seam<'_>) -> Result<Aside> {
    if let Err(failure) = check_aside(&aside.moved, target, expected, seam) {
        if let Err(recovery) = restore_folder(&aside.moved, target, seam) {
            let _ = aside.dir.keep();
            return Err(recovery);
        }
        return Err(failure);
    }
    Ok(aside)
}

fn restore_folder(from: &Path, to: &Path, seam: Seam<'_>) -> Result<()> {
    seam(&Step::Restore)
        .and_then(|()| assistant_install::rename_noreplace(from, to))
        .map_err(|error| Error::io("move back", from, &error))
}

/// Syncs a directory after a rename; a failure only loses durability.
fn sync_dir(dir: &Path) {
    let _ = fs::File::open(dir).and_then(|directory| directory.sync_all());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::assistant::bundle::FILES;

    #[test]
    fn update_keeps_a_concurrently_created_empty_directory_and_the_previous_bundle() {
        let skills = tempfile::tempdir().unwrap();
        let target = skills.path().join("dalo-mcp");
        install(&target, &Folder::Missing, FILES, &mut |_| Ok(())).unwrap();
        let previous = classify_target(&target);
        assert!(matches!(previous, Folder::Own(_)));

        let error = install(&target, &previous, FILES, &mut |step| {
            if *step == Step::Swap {
                fs::create_dir(&target)?;
            }
            Ok(())
        })
        .unwrap_err();

        let Error::Io {
            operation, path, ..
        } = error
        else {
            panic!("expected the recovery path");
        };
        assert_eq!(operation, "move back");
        assert_eq!(classify_target(&path), previous);
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    }
}
