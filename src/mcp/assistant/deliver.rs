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
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::bundle::BundleFile;
use super::receipt::{RECEIPT_FILE, Receipt};
use super::target::{Folder, classify, classify_target};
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
        write_file(staging.path(), name, bytes).map_err(|error| {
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
    match expected {
        Folder::Missing => {
            fs::rename(staging.path(), target)
                .map_err(|error| Error::io("rename", target, &error))?;
            let _ = staging.keep();
        }
        _ => {
            let aside = move_aside(target, parent, PREVIOUS_PREFIX)?;
            let aside = verify_aside(aside, target, expected, seam)?;
            let swapped = seam(&Step::Swap).and_then(|()| fs::rename(staging.path(), target));
            if let Err(error) = swapped {
                // Put the old folder back; it was verified as own.
                restore(aside, target, seam)?;
                return Err(Error::io("rename", target, &error));
            }
            let _ = staging.keep();
            // Deletes the old folder; a failure leaves a leftover.
            drop(aside);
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
    let aside = move_aside(target, parent, REMOVING_PREFIX)?;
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

/// Moves the folder into a fresh sibling temporary directory.
fn move_aside(target: &Path, parent: &Path, prefix: &str) -> Result<Aside> {
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(parent)
        .map_err(|error| Error::io("create directory", parent, &error))?;
    let moved = dir.path().join(ASIDE_FOLDER);
    fs::rename(target, &moved).map_err(|error| Error::io("rename", target, &error))?;
    Ok(Aside { dir, moved })
}

/// Verifies the folder moved aside against what the target was classified
/// as (it may have changed between the re-check and the move), and moves
/// it back when it differs or the seam fails.
fn verify_aside(aside: Aside, target: &Path, expected: &Folder, seam: Seam<'_>) -> Result<Aside> {
    let failure = match seam(&Step::Aside) {
        Err(error) => Error::io("rename", target, &error),
        Ok(()) => {
            let now = classify_target(&aside.moved);
            if now == *expected {
                return Ok(aside);
            }
            changed(now, target)
        }
    };
    restore(aside, target, seam)?;
    Err(failure)
}

/// Moves the folder aside back to `target`. When that fails (or something
/// new is at `target`), the temporary directory is kept, and the error
/// names the folder in it.
fn restore(aside: Aside, target: &Path, seam: Seam<'_>) -> Result<()> {
    let result = seam(&Step::Restore).and_then(|()| {
        if fs::symlink_metadata(target).is_ok() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        fs::rename(&aside.moved, target)
    });
    match result {
        Ok(()) => Ok(()),
        Err(error) => {
            let kept = aside.dir.keep();
            Err(Error::io("move back", kept.join(ASIDE_FOLDER), &error))
        }
    }
}

/// Writes the new file `name` (a relative path of `/`-separated parts)
/// below `root` and syncs it. Missing directories between `root` and the
/// file are created one by one; `root` itself never is, so a staging
/// directory that vanished fails the write (`NotFound`) instead of being
/// recreated, and an existing entry on the way must be a real directory.
fn write_file(root: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut dir = root.to_path_buf();
    let mut parts: Vec<&str> = name.split('/').collect();
    let file_name = parts.pop().unwrap_or_default();
    for part in parts {
        dir.push(part);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && is_real_dir(&dir) => {}
            Err(error) => return Err(error),
        }
    }
    if !is_real_dir(root) {
        return Err(io::ErrorKind::NotFound.into());
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(file_name))?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Syncs a directory after a rename; a failure only loses durability.
fn sync_dir(dir: &Path) {
    let _ = fs::File::open(dir).and_then(|directory| directory.sync_all());
}
