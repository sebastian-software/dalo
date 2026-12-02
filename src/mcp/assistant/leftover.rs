//! Leftovers of an interrupted write: the hidden temporary directories
//! [`super::deliver`] creates next to a skill folder
//! (`.dalo-mcp-staging.*`, `.dalo-mcp-previous.*` and `.dalo-mcp-removing.*`), left
//! behind when dalo mcp was killed or a cleanup failed.
//!
//! A leftover is dalo-mcp's own (and may be removed) only when it provably
//! holds nothing but dalo-mcp's files:
//!
//! - a staging directory that verifies against its receipt, or, before the
//!   receipt was written, whose files are all files of the embedded bundle
//!   with the bundle's contents;
//! - a `previous` or `removing` directory that holds nothing, or only the
//!   moved folder, and that folder is dalo-mcp's own and unmodified.
//!
//! Anything else (another entry, a changed file, a symlink, a partly
//! deleted folder) is reported and never touched. A leftover that is itself
//! a symlink is never followed.
//!
//! A leftover whose directory was modified less than [`IN_PROGRESS`] ago
//! (or whose modification time cannot be read or lies in the future) may
//! belong to another dalo mcp run that is still writing; it is reported as in
//! progress and never touched, own or not.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::bundle::BundleFile;
use super::deliver::{ASIDE_FOLDER, PREVIOUS_PREFIX, REMOVING_PREFIX, STAGING_PREFIX};
use super::target::{Folder, ForeignReason, classify, hash_file, walk};

/// The most entries dalo mcp reads in a `skills` folder when it looks for
/// leftovers.
const MAX_SCAN: usize = 10_000;

/// How long after its last modification a leftover counts as another
/// run's write in progress. A write takes well under a second; ten minutes
/// leaves room for a slow disk or a suspended machine.
pub const IN_PROGRESS: Duration = Duration::from_secs(10 * 60);

/// A leftover directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// The directory.
    pub path: PathBuf,
    /// Whether it provably holds only dalo-mcp's files.
    pub own: bool,
    /// Whether it was modified within [`IN_PROGRESS`]: another run may
    /// still be writing it.
    pub in_progress: bool,
}

/// The leftovers in `skills`, by name. Nothing when `skills` is missing,
/// is not a real directory (a symlink is never followed) or cannot be read.
#[must_use]
pub fn find(skills: &Path, files: &[BundleFile]) -> Vec<Leftover> {
    let is_dir = fs::symlink_metadata(skills).is_ok_and(|meta| meta.is_dir());
    let Some(entries) = is_dir.then(|| fs::read_dir(skills).ok()).flatten() else {
        return Vec::new();
    };
    let mut found: Vec<Leftover> = entries
        .take(MAX_SCAN)
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let name = name.to_str()?;
            let prefix = [STAGING_PREFIX, PREVIOUS_PREFIX, REMOVING_PREFIX]
                .into_iter()
                .find(|prefix| name.starts_with(prefix))?;
            let path = entry.path();
            let own = is_own(&path, prefix, files);
            let in_progress = is_recent(&path);
            Some(Leftover {
                path,
                own,
                in_progress,
            })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// Whether `path` (not followed when it is a symlink) was modified within
/// [`IN_PROGRESS`]; an unreadable or future modification time counts as
/// recent, so that dalo mcp fails closed.
#[must_use]
pub fn is_recent(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_none_or(|age| age < IN_PROGRESS)
}

/// Whether a leftover (named with `prefix`) holds only dalo-mcp's files.
#[must_use]
pub fn is_own(path: &Path, prefix: &str, files: &[BundleFile]) -> bool {
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    if prefix == STAGING_PREFIX {
        return match classify(path) {
            Folder::Own(_) => true,
            Folder::Foreign(ForeignReason::NoReceipt) => only_bundle_files(path, files),
            _ => false,
        };
    }
    let Ok(entries) = fs::read_dir(path) else {
        return false;
    };
    let names: Vec<_> = entries
        .take(2)
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect();
    match names.as_slice() {
        [] => true,
        [Ok(name)] if name == ASIDE_FOLDER => {
            let folder = path.join(ASIDE_FOLDER);
            fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir())
                && matches!(classify(&folder), Folder::Own(_))
        }
        _ => false,
    }
}

/// Whether every file below `dir` is a file of the bundle with the
/// bundle's contents (an interrupted staging directory without a receipt).
fn only_bundle_files(dir: &Path, files: &[BundleFile]) -> bool {
    let mut found = BTreeMap::new();
    if walk(dir, "", 0, &mut found).is_err() {
        return false;
    }
    found.iter().all(|(name, path)| {
        files
            .iter()
            .find(|file| file.path == name)
            .is_some_and(|file| hash_file(path).as_deref() == Some(file.hash().as_str()))
    })
}

/// Removes an own leftover after checking again that it is own and not in
/// progress.
///
/// # Errors
///
/// The I/O error of the removal; [`std::io::ErrorKind::InvalidData`] when
/// the leftover is no longer provably own or was modified recently.
pub fn remove(leftover: &Path, files: &[BundleFile]) -> std::io::Result<()> {
    let name = leftover
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let prefix = [STAGING_PREFIX, PREVIOUS_PREFIX, REMOVING_PREFIX]
        .into_iter()
        .find(|prefix| name.starts_with(prefix));
    match prefix {
        Some(prefix) if !is_recent(leftover) && is_own(leftover, prefix, files) => {
            fs::remove_dir_all(leftover)
        }
        _ => Err(std::io::ErrorKind::InvalidData.into()),
    }
}
