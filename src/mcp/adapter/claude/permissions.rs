//! The only writer of the Claude Code user settings file: it
//! adds and removes rules dalo mcp owns in `permissions.allow`,
//! `permissions.ask` and `permissions.deny`, and nothing else.
//!
//! **Location.** `$CLAUDE_CONFIG_DIR/settings.json`, otherwise
//! `$HOME/.claude/settings.json`, resolved by the same function as the
//! approval read (`settings::user_settings_file`). The config root is the
//! file's directory. An empty `CLAUDE_CONFIG_DIR` or a missing `HOME` is an
//! unknown location and refused. Only [`SettingsLocation::resolve`] builds a
//! [`SettingsLocation`], and the reader and writer take nothing else, so no
//! caller can point them at another path. Project settings are never handled
//! here.
//!
//! **Symlinks**. A symlinked `settings.json` is
//! followed exactly one hop (a relative link target resolves against the
//! link's directory) and its target is read and written; the link itself is
//! kept. Directory symlinks among the parents are transparent. Refused, fail
//! closed:
//!
//! - a dangling link: its target is never created;
//! - a chain, where the one-hop target is itself a symlink: Claude Code's
//!   writer follows exactly one `readlink` hop, so following further would
//!   write a different file than Claude Code reads;
//! - a target named `settings.local.json`;
//! - a target `settings.json` whose directory is named `.claude` (before or
//!   after canonicalization) but is not the canonicalized config root.
//!
//! **Read and parse.** Through `read_regular_capped` at the resolved target,
//! capped at [`MAX_REPOSITORY_FILE_BYTES`]; parsed strictly by
//! [`splice::parse`]. Every refusal is a [`Refusal`] with a stable code and
//! carries no excerpt and no foreign key or value. No backup is written.
//!
//! **Write.** [`apply`] plans an [`EditSet`], splices only the changed
//! arrays and writes atomically with the existing file mode. The persist seam
//! re-resolves the location, requires the same target and compares the
//! re-read bytes with the in-memory original (no whole-file hash is kept
//! anywhere); a change is refused as [`Refusal::Stale`] and nothing is
//! written. After the persist the file is read back; when the owned edits are
//! not as intended, the original bytes are restored (or the file this write
//! created is removed), but only while the location still resolves to the
//! same target holding exactly the bytes dalo mcp wrote: a change made by
//! someone else after the persist is never overwritten, and the result is
//! reported as not restored. A missing file is created with only the owned
//! arrays and mode `0600`, by a no-clobber persist, so a file that appears
//! after the recheck is never replaced (refused as [`Refusal::Stale`]). A
//! missing config root is created with mode `0700`, but only that one level:
//! a missing parent of the config root is refused. A config root this write
//! created is removed again, if it is still empty, when the write is refused
//! or fails or the created file is removed by the restore. The whole
//! transaction holds the destination lock (see `crate::destination_lock`):
//! on the target's directory, or on the nearest existing ancestor until the
//! config root exists, which is locked before its file is written. Edits
//! that leave the file as it is take no lock.
//!
//! **Read-only query.** [`read_presence`] resolves and parses the same way
//! and answers only whether a rule string is in a rule array; a missing file
//! has no rules.

mod splice;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::settings::user_settings_file;
use crate::destination_lock::DestinationLock;
use crate::mcp::adapter::discovery::file_mode;
use crate::mcp::adapter::{Hooks, MAX_REPOSITORY_FILE_BYTES};
use crate::mcp::error::{Error, Result};
use crate::mcp::store::{CappedReadError, Environment, StoreWarning, read_regular_capped};

/// The file name of the user settings file.
const SETTINGS_FILE: &str = "settings.json";
/// The project-local settings file name, never a valid target.
const LOCAL_SETTINGS_FILE: &str = "settings.local.json";
/// The name of a Claude Code configuration directory.
const CLAUDE_DIR: &str = ".claude";

/// One of the three rule arrays of `permissions`, in their fixed insertion
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RuleArray {
    /// `permissions.allow`.
    Allow,
    /// `permissions.ask`.
    Ask,
    /// `permissions.deny`.
    Deny,
}

impl RuleArray {
    /// All arrays, in insertion order.
    pub(crate) const ALL: [RuleArray; 3] = [RuleArray::Allow, RuleArray::Ask, RuleArray::Deny];

    /// The key inside `permissions`.
    pub(crate) fn key(self) -> &'static str {
        match self {
            RuleArray::Allow => "allow",
            RuleArray::Ask => "ask",
            RuleArray::Deny => "deny",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Why the settings file is not read or written. Nothing was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Refusal {
    /// `CLAUDE_CONFIG_DIR` is set but empty, or `HOME` is missing.
    #[error("the Claude Code user settings location is unknown")]
    UnknownLocation,
    /// The settings file is a symlink whose target does not exist.
    #[error("the Claude Code user settings file is a dangling symlink")]
    DanglingSymlink,
    /// The settings file's symlink target is itself a symlink.
    #[error("the Claude Code user settings file is a chain of symlinks")]
    SymlinkChain,
    /// The symlink target is a project-local settings file.
    #[error("the Claude Code user settings file links to a settings.local.json")]
    LocalSettingsTarget,
    /// The symlink target is the settings file of another `.claude`
    /// directory than the config root.
    #[error("the Claude Code user settings file links into another .claude directory")]
    ForeignClaudeDirectory,
    /// The config root is missing and so is its parent.
    #[error("the parent of the Claude Code configuration directory does not exist")]
    ConfigRootParentMissing,
    /// The target is a directory, a FIFO or another non-regular file.
    #[error("the Claude Code user settings file is not a regular file")]
    NotRegularFile,
    /// The file is larger than the read cap.
    #[error("the Claude Code user settings file is larger than 1 MiB")]
    TooLarge,
    /// The file is not valid JSON (comments and trailing commas included).
    #[error("the Claude Code user settings file is not valid JSON")]
    InvalidJson,
    /// The top level is not a JSON object.
    #[error("the Claude Code user settings file is not a JSON object")]
    NotAnObject,
    /// `permissions` is not a JSON object.
    #[error("`permissions` in the Claude Code user settings is not a JSON object")]
    PermissionsNotAnObject,
    /// A rule array is not a JSON array.
    #[error("`permissions.{}` in the Claude Code user settings is not a JSON array", .0.key())]
    RuleListNotAnArray(RuleArray),
    /// A duplicate key on the path `permissions` / `permissions.<array>`.
    #[error(
        "the Claude Code user settings file has a duplicate `permissions`, `permissions.allow`, \
         `permissions.ask` or `permissions.deny` key"
    )]
    DuplicateKey,
    /// The file changed between the read and the persist.
    #[error("the Claude Code user settings file changed while dalo mcp was editing it")]
    Stale,
}

impl Refusal {
    /// The stable code of the refusal.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Refusal::UnknownLocation => "unknown_location",
            Refusal::DanglingSymlink => "dangling_symlink",
            Refusal::SymlinkChain => "symlink_chain",
            Refusal::LocalSettingsTarget => "local_settings_target",
            Refusal::ForeignClaudeDirectory => "foreign_claude_directory",
            Refusal::ConfigRootParentMissing => "config_root_parent_missing",
            Refusal::NotRegularFile => "not_a_regular_file",
            Refusal::TooLarge => "too_large",
            Refusal::InvalidJson => "invalid_json",
            Refusal::NotAnObject => "not_an_object",
            Refusal::PermissionsNotAnObject => "permissions_not_an_object",
            Refusal::RuleListNotAnArray(_) => "rule_list_not_an_array",
            Refusal::DuplicateKey => "duplicate_key",
            Refusal::Stale => "stale",
        }
    }
}

/// A failed read or write of the settings file.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PermissionsError {
    /// Refused; nothing was written.
    #[error(transparent)]
    Refused(Refusal),
    /// An I/O error, or a test seam's error.
    #[error(transparent)]
    Failed(Error),
    /// The written file did not read back with the intended edits. The
    /// original state was restored unless `restored` is false.
    #[error("the Claude Code user settings file did not read back as written")]
    NotVerified {
        /// Whether the original bytes were restored (or the created file
        /// removed). `false` also when the file no longer held the bytes
        /// dalo mcp wrote: a concurrent change is left as it is.
        restored: bool,
    },
}

impl From<Refusal> for PermissionsError {
    fn from(refusal: Refusal) -> Self {
        PermissionsError::Refused(refusal)
    }
}

impl From<Error> for PermissionsError {
    fn from(error: Error) -> Self {
        PermissionsError::Failed(error)
    }
}

/// The resolved location of the user settings file. Only
/// [`SettingsLocation::resolve`] constructs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettingsLocation {
    /// `<config root>/settings.json`, before following a symlink.
    file: PathBuf,
    /// `$CLAUDE_CONFIG_DIR` or `$HOME/.claude`.
    root: PathBuf,
}

impl SettingsLocation {
    /// Resolves the user settings file of `env`.
    pub(crate) fn resolve(env: &Environment) -> std::result::Result<Self, Refusal> {
        let file = user_settings_file(env).ok_or(Refusal::UnknownLocation)?;
        let root = file.parent().ok_or(Refusal::UnknownLocation)?.to_path_buf();
        Ok(SettingsLocation { file, root })
    }

    /// The settings file, before following a symlink.
    pub(crate) fn file(&self) -> &Path {
        &self.file
    }
}

/// The file the reader and writer act on, after the one-hop symlink rule.
/// Only [`resolve_target`] constructs it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    /// The file to read and write.
    path: PathBuf,
    /// `None` when the file is missing (and not a dangling link).
    existing: Option<Existing>,
}

/// An existing target.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Existing {
    /// The canonicalized path, compared by the recheck.
    canonical: PathBuf,
    /// The permission bits to keep.
    mode: Option<u32>,
}

fn io_failure(operation: &'static str, path: &Path, error: &io::Error) -> PermissionsError {
    PermissionsError::Failed(Error::io(operation, path, error))
}

/// Applies the one-hop symlink rule and the target refusals.
fn resolve_target(location: &SettingsLocation) -> std::result::Result<Target, PermissionsError> {
    let link = &location.file;
    let metadata = match fs::symlink_metadata(link) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Target {
                path: link.clone(),
                existing: None,
            });
        }
        Err(error) => return Err(io_failure("read", link, &error)),
    };
    let path = if metadata.file_type().is_symlink() {
        let destination = fs::read_link(link).map_err(|error| io_failure("read", link, &error))?;
        let destination = if destination.is_absolute() {
            destination
        } else {
            location.root.join(destination)
        };
        match fs::symlink_metadata(&destination) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(Refusal::SymlinkChain.into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(Refusal::DanglingSymlink.into());
            }
            Err(error) => return Err(io_failure("read", &destination, &error)),
        }
        check_destination(location, &destination)?;
        destination
    } else {
        link.clone()
    };
    let canonical = fs::canonicalize(&path).map_err(|error| io_failure("read", &path, &error))?;
    let mode = fs::metadata(&path)
        .map_err(|error| io_failure("read", &path, &error))
        .map(|metadata| file_mode(&metadata))?;
    Ok(Target {
        path,
        existing: Some(Existing { canonical, mode }),
    })
}

/// Refuses a symlink target outside the user scope.
fn check_destination(
    location: &SettingsLocation,
    destination: &Path,
) -> std::result::Result<(), PermissionsError> {
    let name = destination.file_name();
    if name.is_some_and(|name| name == LOCAL_SETTINGS_FILE) {
        return Err(Refusal::LocalSettingsTarget.into());
    }
    if name.is_some_and(|name| name != SETTINGS_FILE) {
        return Ok(());
    }
    let Some(parent) = destination.parent() else {
        return Ok(());
    };
    let canonical_parent =
        fs::canonicalize(parent).map_err(|error| io_failure("read", parent, &error))?;
    let named_claude = |path: &Path| path.file_name().is_some_and(|name| name == CLAUDE_DIR);
    if !named_claude(parent) && !named_claude(&canonical_parent) {
        return Ok(());
    }
    let root = fs::canonicalize(&location.root)
        .map_err(|error| io_failure("read", &location.root, &error))?;
    if canonical_parent == root {
        Ok(())
    } else {
        Err(Refusal::ForeignClaudeDirectory.into())
    }
}

/// Reads an existing target through the capped, no-follow open.
fn read_target(path: &Path) -> std::result::Result<Vec<u8>, PermissionsError> {
    read_regular_capped(path, MAX_REPOSITORY_FILE_BYTES).map_err(|error| match error {
        CappedReadError::NotRegular => Refusal::NotRegularFile.into(),
        CappedReadError::TooLarge => Refusal::TooLarge.into(),
        CappedReadError::Io(error) => io_failure("read", path, &error),
    })
}

/// The target and its bytes; `None` for a missing file.
fn read(
    location: &SettingsLocation,
) -> std::result::Result<(Target, Option<Vec<u8>>), PermissionsError> {
    let target = resolve_target(location)?;
    let bytes = match target.existing {
        Some(_) => Some(read_target(&target.path)?),
        None => None,
    };
    Ok((target, bytes))
}

/// One planned change of a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Remove,
}

/// The owned rules to add and remove, and the arrays dalo mcp inserted
/// earlier. A later call for the same array and rule replaces an earlier
/// one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EditSet {
    ops: BTreeMap<(RuleArray, String), Op>,
    inserted: BTreeSet<RuleArray>,
}

impl EditSet {
    /// An empty edit set.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Appends `rule` to `array`, unless a decoded-equal element exists.
    pub(crate) fn add(&mut self, array: RuleArray, rule: impl Into<String>) -> &mut Self {
        self.ops.insert((array, rule.into()), Op::Add);
        self
    }

    /// Removes the last decoded-equal occurrence of `rule` from `array`.
    pub(crate) fn remove(&mut self, array: RuleArray, rule: impl Into<String>) -> &mut Self {
        self.ops.insert((array, rule.into()), Op::Remove);
        self
    }

    /// Records that dalo mcp inserted `array` earlier, so it is removed when
    /// this edit empties it.
    pub(crate) fn inserted_earlier(&mut self, array: RuleArray) -> &mut Self {
        self.inserted.insert(array);
        self
    }
}

/// What a write did to one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuleResult {
    /// Appended.
    Added,
    /// Not appended: a decoded-equal element already exists.
    AlreadyPresent,
    /// One occurrence (the last) removed.
    Removed,
    /// Not removed: no decoded-equal element exists.
    Absent,
}

/// The result of one rule of an [`EditSet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleOutcome {
    /// The array.
    pub(crate) array: RuleArray,
    /// The owned rule string.
    pub(crate) rule: String,
    /// What happened.
    pub(crate) result: RuleResult,
}

/// The result of [`apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WriteOutcome {
    /// Whether the file was written (`false` for a no-op edit set).
    pub(crate) written: bool,
    /// Whether this write created the file.
    pub(crate) created: bool,
    /// The file written: the symlink target for a symlinked file.
    pub(crate) target: PathBuf,
    /// The result per rule, ordered by array and rule.
    pub(crate) rules: Vec<RuleOutcome>,
    /// The arrays this write inserted, to record as inserted by dalo-mcp.
    pub(crate) inserted_arrays: BTreeSet<RuleArray>,
    /// The inserted arrays this write removed because they became empty.
    pub(crate) removed_arrays: BTreeSet<RuleArray>,
    /// Non-fatal conditions of the atomic write.
    pub(crate) warnings: Vec<StoreWarning>,
}

/// A write of the target.
enum Change<'a> {
    /// Replace the existing file with `bytes`, keeping `mode`.
    Replace { bytes: &'a [u8], mode: Option<u32> },
    /// Create the missing file with `bytes` (no clobber); first the config
    /// root, when `root` says it is missing.
    Create { bytes: &'a [u8], root: bool },
    /// Remove the file this run created; then the config root, when `root`
    /// says this run created it and it is empty.
    RemoveCreated { root: bool },
}

/// Whether the config root is missing, so creating the file creates it.
fn root_missing(location: &SettingsLocation) -> bool {
    fs::symlink_metadata(&location.root).is_err()
}

/// Locks the target's parent directory when `lock` is still on a farther
/// ancestor (see `crate::destination_lock`).
fn lock_parent(lock: &mut DestinationLock, target: &Target) -> Result<()> {
    lock.lock_parent()
        .map_err(|error| Error::io("lock native settings", &target.path, &error))
}

/// The only function that writes: it creates the missing config root (one
/// level), writes the target atomically or removes a file this run created,
/// and removes a config root it created when that is empty again. On every
/// path it locks the target's parent through `lock` once the parent exists
/// and before the write or removal. `recheck` runs right before the persist
/// or the removal; its error aborts both.
fn commit(
    location: &SettingsLocation,
    target: &Target,
    change: Change<'_>,
    lock: &mut DestinationLock,
    recheck: impl FnOnce(&Path) -> Result<()>,
) -> std::result::Result<Option<StoreWarning>, PermissionsError> {
    match change {
        Change::Replace { bytes, mode } => {
            lock_parent(lock, target)?;
            Ok(crate::mcp::store::write_atomic_file(
                &target.path,
                bytes,
                mode,
                recheck,
            )?)
        }
        Change::Create { bytes, root } => {
            if root {
                let parent_exists = location
                    .root
                    .parent()
                    .is_some_and(|parent| fs::metadata(parent).is_ok_and(|meta| meta.is_dir()));
                if !parent_exists {
                    return Err(Refusal::ConfigRootParentMissing.into());
                }
                // A root that appeared since the plan is a concurrent change,
                // like a file that appears before the create.
                match crate::mcp::store::create_dir(&location.root) {
                    Ok(()) => {}
                    Err(Error::Io {
                        kind: io::ErrorKind::AlreadyExists,
                        ..
                    }) => return Err(Refusal::Stale.into()),
                    Err(error) => return Err(error.into()),
                }
            }
            let written = lock_parent(lock, target).and_then(|()| {
                crate::mcp::store::write_atomic_new_file(&target.path, bytes, None, recheck)
            });
            if written.is_err() && root {
                // Only an empty directory is removed; a non-empty one stays.
                let _ = fs::remove_dir(&location.root);
            }
            match written {
                Ok(warning) => Ok(warning),
                Err(Error::Io {
                    kind: io::ErrorKind::AlreadyExists,
                    ..
                }) => Err(Refusal::Stale.into()),
                Err(error) => Err(error.into()),
            }
        }
        Change::RemoveCreated { root } => {
            lock_parent(lock, target)?;
            recheck(&target.path)?;
            fs::remove_file(&target.path)
                .map_err(|error| io_failure("remove", &target.path, &error))?;
            if root {
                let _ = fs::remove_dir(&location.root);
            }
            Ok(None)
        }
    }
}

/// Whether the location still resolves to `target` with `original` bytes.
fn unchanged(location: &SettingsLocation, target: &Target, original: Option<&[u8]>) -> bool {
    match (resolve_target(location), original) {
        (Ok(current), Some(original)) => {
            current == *target
                && read_target(&current.path).is_ok_and(|bytes| bytes.as_slice() == original)
        }
        (Ok(current), None) => current.existing.is_none(),
        (Err(_), _) => false,
    }
}

/// Whether the location still resolves to the path of `target` and holds
/// exactly `written`; for a target that existed before, also with the same
/// canonical path and mode.
fn still_written(location: &SettingsLocation, target: &Target, written: &[u8]) -> bool {
    resolve_target(location).is_ok_and(|current| {
        current.path == target.path
            && current.existing.is_some()
            && (target.existing.is_none() || current.existing == target.existing)
            && read_target(&current.path).is_ok_and(|bytes| bytes.as_slice() == written)
    })
}

/// The parsed settings document; a missing file reads as an empty object.
fn parse_settings(original: Option<&[u8]>) -> std::result::Result<splice::Document<'_>, Refusal> {
    splice::parse(original.unwrap_or(splice::EMPTY_OBJECT.as_bytes()))
}

/// The outcome of `plan` for `target` before anything is written.
fn unwritten(target: &Target, plan: &splice::Plan) -> WriteOutcome {
    WriteOutcome {
        written: false,
        created: false,
        target: target.path.clone(),
        rules: plan.rules.clone(),
        inserted_arrays: plan.inserted.clone(),
        removed_arrays: plan.removed.clone(),
        warnings: Vec::new(),
    }
}

/// Applies `edits` to the user settings file at `location`, under the lock
/// of its destination directory (see `crate::destination_lock`); a write
/// that proceeded without that lock carries its warning in
/// [`WriteOutcome::warnings`]. `hooks` are test seams (`before_persist`,
/// `after_persist`, `force_verify_failure`); production passes the default.
pub(crate) fn apply(
    location: &SettingsLocation,
    edits: &EditSet,
    hooks: &Hooks<'_>,
) -> std::result::Result<WriteOutcome, PermissionsError> {
    let destination = resolve_target(location)?;
    // A file the edits leave as it is needs no lock: nothing is written, so
    // there is nothing to wait for and no unlocked write to warn about.
    {
        let (target, original) = read(location)?;
        if target.path != destination.path {
            return Err(Refusal::Stale.into());
        }
        let document = parse_settings(original.as_deref())?;
        let plan = splice::plan(&document, edits);
        if splice::render(&document, &plan).is_none() {
            return Ok(unwritten(&target, &plan));
        }
    }
    let mut destination_lock = crate::destination_lock::acquire(&destination.path)
        .map_err(|error| io_failure("lock native settings", &destination.path, &error))?;
    let (target, original) = read(location)?;
    if target.path != destination.path {
        return Err(Refusal::Stale.into());
    }
    let document = parse_settings(original.as_deref())?;
    let plan = splice::plan(&document, edits);
    let mut outcome = unwritten(&target, &plan);
    let Some(mut updated) = splice::render(&document, &plan) else {
        return Ok(outcome);
    };
    if original.is_none() {
        updated.push('\n');
    }
    let stale = Cell::new(false);
    let recheck = |_temp: &Path| -> Result<()> {
        if let Some(hook) = hooks.before_persist {
            hook()?;
        }
        if unchanged(location, &target, original.as_deref()) {
            Ok(())
        } else {
            stale.set(true);
            Err(Error::HarnessFileChanged {
                path: location.file.clone(),
            })
        }
    };
    let mode = target.existing.as_ref().and_then(|existing| existing.mode);
    let created_root = original.is_none() && root_missing(location);
    let change = match original {
        Some(_) => Change::Replace {
            bytes: updated.as_bytes(),
            mode,
        },
        None => Change::Create {
            bytes: updated.as_bytes(),
            root: created_root,
        },
    };
    match commit(location, &target, change, &mut destination_lock, recheck) {
        Ok(warning) => outcome.warnings.extend(warning),
        Err(_) if stale.get() => return Err(Refusal::Stale.into()),
        Err(error) => return Err(error),
    }
    outcome.warnings.extend(
        destination_lock
            .warning()
            .cloned()
            .map(StoreWarning::DestinationUnlocked),
    );
    outcome.written = true;
    outcome.created = original.is_none();
    if let Some(hook) = hooks.after_persist {
        hook()?;
    }
    let verified = !hooks.force_verify_failure
        && read_target(&target.path).is_ok_and(|bytes| {
            splice::parse(&bytes).is_ok_and(|readback| {
                plan.rules.iter().all(|rule| {
                    readback.count(rule.array, &rule.rule) == plan.expected_count(&document, rule)
                })
            })
        });
    if verified {
        return Ok(outcome);
    }
    // Restore only what dalo mcp wrote: a change made by someone else since
    // the persist is left as it is.
    let restore = match &original {
        Some(bytes) => Change::Replace { bytes, mode },
        None => Change::RemoveCreated { root: created_root },
    };
    let recheck = |_: &Path| -> Result<()> {
        if still_written(location, &target, updated.as_bytes()) {
            Ok(())
        } else {
            Err(Error::HarnessFileChanged {
                path: location.file.clone(),
            })
        }
    };
    let restored = commit(location, &target, restore, &mut destination_lock, recheck).is_ok();
    Err(PermissionsError::NotVerified { restored })
}

/// The bytes of the user settings file at `location`, read with the same
/// one-hop symlink rule, size cap and refusals as [`apply`]; `None` for a
/// missing file. Only the read-only approval read uses it, so the user settings file is resolved by one resolver.
pub(super) fn read_bytes(
    location: &SettingsLocation,
) -> std::result::Result<Option<Vec<u8>>, PermissionsError> {
    read(location).map(|(_, bytes)| bytes)
}

/// The decoded string elements of the rule arrays with their occurrence
/// counts, for presence queries only. Its contents are never exposed (no
/// `Debug` either).
pub(crate) struct Presence {
    arrays: [BTreeMap<String, usize>; 3],
    /// Whether each array exists in the file.
    exists: [bool; 3],
}

impl Presence {
    /// Whether `rule` is an element of `array`.
    pub(crate) fn contains(&self, array: RuleArray, rule: &str) -> bool {
        self.count(array, rule) > 0
    }

    /// How many decoded-equal occurrences of `rule` `array` holds.
    pub(crate) fn count(&self, array: RuleArray, rule: &str) -> usize {
        self.arrays[array.index()].get(rule).copied().unwrap_or(0)
    }

    /// Whether `permissions.<array>` exists, so an addition does not insert
    /// it.
    pub(crate) fn has_array(&self, array: RuleArray) -> bool {
        self.exists[array.index()]
    }

    /// The rules of `server` in every array, for the conflict report (see
    /// [`RuleTally`]).
    pub(crate) fn tally(&self, server: &str, shown: &BTreeSet<String>) -> RuleTally {
        tally(
            RuleArray::ALL.into_iter().flat_map(|array| {
                self.arrays[array.index()]
                    .keys()
                    .map(move |rule| (array, rule.as_str()))
            }),
            server,
            shown,
        )
    }
}

/// The rules of one server in a settings file, for the conflict report of
/// sync. Only the naming
/// allow-list leaves a read: the elements equal to a form in `shown` (the
/// forms dalo mcp derives for the server); every other distinct element whose
/// identifier starts with `mcp__<server>__` is only counted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RuleTally {
    /// The allow-listed elements found, by array.
    pub(crate) found: BTreeSet<(RuleArray, String)>,
    /// The number of the other distinct `mcp__<server>__…` elements, per
    /// array.
    pub(crate) other: usize,
}

/// Tallies the distinct `(array, element)` pairs of a settings file for
/// `server` (see [`RuleTally`]).
pub(super) fn tally<'a>(
    elements: impl IntoIterator<Item = (RuleArray, &'a str)>,
    server: &str,
    shown: &BTreeSet<String>,
) -> RuleTally {
    let prefix = format!("mcp__{server}__");
    let mut result = RuleTally::default();
    let mut seen = BTreeSet::new();
    for (array, element) in elements {
        if !seen.insert((array, element)) {
            continue;
        }
        if shown.contains(element) {
            result.found.insert((array, element.to_owned()));
        } else if element.starts_with(&prefix) {
            result.other += 1;
        }
    }
    result
}

/// Reads the user settings file at `location` without writing, with the
/// same symlink rule and refusals as [`apply`]. A missing file has no rules.
pub(crate) fn read_presence(
    location: &SettingsLocation,
) -> std::result::Result<Presence, PermissionsError> {
    let (_, bytes) = read(location)?;
    let Some(bytes) = bytes else {
        return Ok(Presence {
            arrays: Default::default(),
            exists: [false; 3],
        });
    };
    let document = splice::parse(&bytes)?;
    Ok(Presence {
        arrays: RuleArray::ALL.map(|array| document.counts(array)),
        exists: RuleArray::ALL.map(|array| document.has_array(array)),
    })
}

#[cfg(test)]
mod tests;
