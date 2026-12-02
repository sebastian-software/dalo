//! The skill folders: where each harness reads the dalo mcp skill, and what a
//! folder on disk is (missing, own, modified, foreign or a Dalo link).
//!
//! Targets (verified in the WP6 spike with Claude Code 2.1.312 and Codex
//! 0.165.0):
//!
//! - Claude Code: `$CLAUDE_CONFIG_DIR/skills/dalo-mcp` when the variable holds
//!   an absolute path, otherwise (unset) `$HOME/.claude/skills/dalo-mcp`. A set
//!   but empty value makes Claude Code read `skills/` relative to its own
//!   working directory, and a relative value is resolved against Claude
//!   Code's working directory too, which dalo mcp cannot know; in both cases the
//!   target is unknown and nothing is written for Claude Code (fail closed).
//! - Codex: `$HOME/.agents/skills/dalo-mcp`. Codex also reads
//!   `$CODEX_HOME/skills`; that folder and `$HOME/.codex/skills` are probed
//!   for a dalo mcp skill dalo mcp did not write, which Codex would list twice.
//!
//! Classification never follows a symlinked target or a symlinked `skills`
//! parent: such a target is foreign, or a Dalo delivery when the link
//! matches Dalo's layout. A probe is only read, so its parents may be
//! links.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use super::bundle::{SKILL_NAME, file_hash};
use super::receipt::{MAX_RECEIPT_LEN, RECEIPT_FILE, Receipt};
use crate::mcp::error::Result;
use crate::mcp::store::Environment;

/// The largest skill file dalo mcp hashes; a larger file counts as changed.
const MAX_FILE_LEN: u64 = 1024 * 1024;
/// The most entries dalo mcp walks in a folder; more count as modified.
const MAX_ENTRIES: usize = 1000;
/// The deepest directory nesting dalo mcp walks; deeper counts as modified.
const MAX_DEPTH: usize = 8;

/// The harness a skill folder is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TargetHarness {
    /// Claude Code.
    Claude,
    /// Codex.
    Codex,
}

impl TargetHarness {
    /// The stable string form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            TargetHarness::Claude => "claude",
            TargetHarness::Codex => "codex",
        }
    }
}

/// A folder dalo mcp may write the skill to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The harness.
    pub harness: TargetHarness,
    /// The folder, `<skills>/dalo-mcp`; `None` when it cannot be known (see
    /// [`Unknown`]).
    pub path: Option<PathBuf>,
    /// Why the folder is unknown, when it is.
    pub unknown: Option<Unknown>,
}

/// Why the Claude Code folder is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    /// `CLAUDE_CONFIG_DIR` is set but empty.
    Empty,
    /// `CLAUDE_CONFIG_DIR` is a relative path.
    Relative,
}

/// A folder dalo mcp only reads, to report a copy of the skill it did not
/// write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbePath {
    /// The harness that reads it.
    pub harness: TargetHarness,
    /// The folder, `<skills>/dalo-mcp`.
    pub path: PathBuf,
}

/// The write targets, in harness order.
///
/// # Errors
///
/// [`crate::mcp::error::Error::HomeUnset`] without `HOME`, and the errors of
/// [`Environment::absolute`].
pub fn targets(env: &Environment) -> Result<Vec<Target>> {
    let home = env.home()?;
    let (claude, unknown) = match env.claude_config_dir.as_deref().map(Path::new) {
        None => (
            Some(home.join(".claude").join("skills").join(SKILL_NAME)),
            None,
        ),
        Some(dir) if dir.as_os_str().is_empty() => (None, Some(Unknown::Empty)),
        Some(dir) if !dir.is_absolute() => (None, Some(Unknown::Relative)),
        Some(dir) => (
            Some(env.absolute(dir)?.join("skills").join(SKILL_NAME)),
            None,
        ),
    };
    Ok(vec![
        Target {
            harness: TargetHarness::Claude,
            path: claude,
            unknown,
        },
        Target {
            harness: TargetHarness::Codex,
            path: Some(home.join(".agents").join("skills").join(SKILL_NAME)),
            unknown: None,
        },
    ])
}

/// The probed folders: `$CODEX_HOME/skills/dalo-mcp` and
/// `$HOME/.codex/skills/dalo-mcp`, once each.
///
/// # Errors
///
/// See [`Environment::codex_home`].
pub fn probes(env: &Environment) -> Result<Vec<ProbePath>> {
    let mut paths = vec![env.codex_home()?.join("skills").join(SKILL_NAME)];
    let default = env.home()?.join(".codex").join("skills").join(SKILL_NAME);
    if !paths.contains(&default) {
        paths.push(default);
    }
    Ok(paths
        .into_iter()
        .map(|path| ProbePath {
            harness: TargetHarness::Codex,
            path,
        })
        .collect())
}

/// Why a folder is foreign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignReason {
    /// A real folder without a dalo mcp receipt.
    NoReceipt,
    /// The folder is a symlink that is not a Dalo link.
    Symlink,
    /// The `skills` parent is a symlink; it is never followed.
    SymlinkedParent,
    /// The folder or its `skills` parent is not a directory.
    NotADirectory,
}

impl ForeignReason {
    /// The stable string form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ForeignReason::NoReceipt => "no-receipt",
            ForeignReason::Symlink => "symlink",
            ForeignReason::SymlinkedParent => "symlinked-parent",
            ForeignReason::NotADirectory => "not-a-directory",
        }
    }
}

/// Why an own folder (one with a dalo mcp receipt) is modified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifiedReason {
    /// The receipt cannot be read, is not a valid version-1 receipt of this
    /// skill, or is not a regular file.
    ReceiptInvalid,
    /// A file differs from its receipt hash (or is too large to hash).
    ChangedFile,
    /// A file of the receipt is missing.
    MissingFile,
    /// A file exists that the receipt does not list.
    ExtraFile,
    /// The folder holds a symlink, a special file, a name that is not
    /// UTF-8, or more entries or nesting than dalo mcp walks.
    SpecialEntry,
}

impl ModifiedReason {
    /// The stable string form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ModifiedReason::ReceiptInvalid => "receipt-invalid",
            ModifiedReason::ChangedFile => "changed-file",
            ModifiedReason::MissingFile => "missing-file",
            ModifiedReason::ExtraFile => "extra-file",
            ModifiedReason::SpecialEntry => "special-entry",
        }
    }
}

/// What a folder on disk is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Folder {
    /// Nothing exists at the path.
    Missing,
    /// dalo mcp wrote it and it equals its receipt.
    Own(Receipt),
    /// It carries a dalo mcp receipt but differs from it.
    Modified(ModifiedReason),
    /// Something dalo mcp did not write.
    Foreign(ForeignReason),
    /// A Dalo link (see [`is_dalo_link`]).
    DaloLink,
}

/// Classifies a write target. Never follows the folder or its parent when
/// either is a symlink.
#[must_use]
pub fn classify_target(path: &Path) -> Folder {
    if let Some(parent) = path.parent() {
        match fs::symlink_metadata(parent) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Folder::Foreign(ForeignReason::SymlinkedParent);
            }
            Ok(meta) if !meta.is_dir() => return Folder::Foreign(ForeignReason::NotADirectory),
            Ok(_) => {}
            // A missing parent has no folder below it; any other error is
            // treated as a foreign folder, so nothing is written.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Folder::Missing,
            Err(_) => return Folder::Foreign(ForeignReason::NotADirectory),
        }
    }
    classify(path)
}

/// Classifies a probed folder; its parents may be followed, the folder
/// itself is not.
#[must_use]
pub fn classify_probe(path: &Path) -> Folder {
    classify(path)
}

/// Classifies a folder without looking at its parent.
pub(super) fn classify(path: &Path) -> Folder {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Folder::Missing,
        Err(_) => return Folder::Foreign(ForeignReason::NotADirectory),
    };
    if meta.file_type().is_symlink() {
        return if is_dalo_link(path) {
            Folder::DaloLink
        } else {
            Folder::Foreign(ForeignReason::Symlink)
        };
    }
    if !meta.is_dir() {
        return Folder::Foreign(ForeignReason::NotADirectory);
    }
    let receipt_path = path.join(RECEIPT_FILE);
    let receipt = match fs::symlink_metadata(&receipt_path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Folder::Foreign(ForeignReason::NoReceipt);
        }
        Ok(meta) if meta.is_file() && meta.len() <= MAX_RECEIPT_LEN => {
            match fs::read(&receipt_path)
                .ok()
                .and_then(|bytes| Receipt::parse(&bytes))
            {
                Some(receipt) => receipt,
                None => return Folder::Modified(ModifiedReason::ReceiptInvalid),
            }
        }
        _ => return Folder::Modified(ModifiedReason::ReceiptInvalid),
    };
    match verify(path, &receipt) {
        Ok(()) => Folder::Own(receipt),
        Err(reason) => Folder::Modified(reason),
    }
}

/// Checks that the folder holds exactly the receipt's files with their
/// hashes, plus the receipt.
fn verify(root: &Path, receipt: &Receipt) -> std::result::Result<(), ModifiedReason> {
    let mut found = BTreeMap::new();
    walk(root, "", 0, &mut found)?;
    found.remove(RECEIPT_FILE);
    for (name, hash) in &receipt.files {
        let Some(path) = found.remove(name) else {
            return Err(ModifiedReason::MissingFile);
        };
        if hash_file(&path).as_deref() != Some(hash.as_str()) {
            return Err(ModifiedReason::ChangedFile);
        }
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(ModifiedReason::ExtraFile)
    }
}

/// Collects the regular files below `dir` by their `/`-separated path;
/// anything else is a [`ModifiedReason::SpecialEntry`].
pub(super) fn walk(
    dir: &Path,
    prefix: &str,
    depth: usize,
    found: &mut BTreeMap<String, PathBuf>,
) -> std::result::Result<(), ModifiedReason> {
    if depth > MAX_DEPTH {
        return Err(ModifiedReason::SpecialEntry);
    }
    let entries = fs::read_dir(dir).map_err(|_| ModifiedReason::SpecialEntry)?;
    for entry in entries {
        let entry = entry.map_err(|_| ModifiedReason::SpecialEntry)?;
        let kind = entry
            .file_type()
            .map_err(|_| ModifiedReason::SpecialEntry)?;
        let name = entry.file_name();
        let name = name.to_str().ok_or(ModifiedReason::SpecialEntry)?;
        let relative = format!("{prefix}{name}");
        if kind.is_dir() {
            walk(&entry.path(), &format!("{relative}/"), depth + 1, found)?;
        } else if kind.is_file() {
            found.insert(relative, entry.path());
        } else {
            return Err(ModifiedReason::SpecialEntry);
        }
        if found.len() > MAX_ENTRIES {
            return Err(ModifiedReason::SpecialEntry);
        }
    }
    Ok(())
}

/// The SHA-256 of a regular file up to [`MAX_FILE_LEN`]; `None` when it
/// cannot be read or is larger.
pub(super) fn hash_file(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_LEN + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_FILE_LEN).then(|| file_hash(&bytes))
}

/// Whether a symlinked skill folder is a Dalo delivery (WP6 spike, Dalo
/// 1.10.0): its link target `P` is absolute and lexically plain, and some
/// ancestor `S` of `P` holds Dalo's `config.toml`, `state.toml` and
/// `lock.toml`, with `P` below `S` at `sources/<id>/checkout/[<subpath>/]dalo-mcp`
/// or `local/skills/dalo-mcp`. Only reads; the link is never followed for a
/// write.
#[must_use]
pub fn is_dalo_link(path: &Path) -> bool {
    let Ok(link) = fs::read_link(path) else {
        return false;
    };
    let plain = link
        .components()
        .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
    if !link.is_absolute() || !plain {
        return false;
    }
    link.ancestors().skip(1).any(|store| {
        ["config.toml", "state.toml", "lock.toml"]
            .iter()
            .all(|file| store.join(file).is_file())
            && link.strip_prefix(store).is_ok_and(is_dalo_layout)
    })
}

/// Whether a path below a Dalo store is a delivered dalo mcp skill.
fn is_dalo_layout(relative: &Path) -> bool {
    let parts: Vec<&OsStr> = relative.iter().collect();
    let skill = OsStr::new(SKILL_NAME);
    match parts.as_slice() {
        [local, skills, name] if *local == "local" && *skills == "skills" => *name == skill,
        [sources, _id, checkout, .., name] if *sources == "sources" && *checkout == "checkout" => {
            *name == skill
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dalo_layouts() {
        for ok in [
            "local/skills/dalo-mcp",
            "sources/dalo-mcp/checkout/dalo-mcp",
            "sources/dalo-mcp/checkout/skills/dalo-mcp",
            "sources/x/checkout/a/b/dalo-mcp",
        ] {
            assert!(is_dalo_layout(Path::new(ok)), "{ok}");
        }
        for bad in [
            "local/skills/other",
            "local/dalo-mcp",
            "sources/dalo-mcp/dalo-mcp",
            "sources/x/checkout/skills/other",
            "other/x/checkout/dalo-mcp",
            "dalo-mcp",
        ] {
            assert!(!is_dalo_layout(Path::new(bad)), "{bad}");
        }
    }

    #[test]
    fn reasons_have_stable_names() {
        assert_eq!(ForeignReason::NoReceipt.as_str(), "no-receipt");
        assert_eq!(ModifiedReason::SpecialEntry.as_str(), "special-entry");
        assert_eq!(TargetHarness::Codex.as_str(), "codex");
    }
}
