//! Serialization for native settings read/modify/write transactions.
//!
//! Dalo writes two native settings files that other programs edit too: the
//! hook sidecars (`dalo sync`) and the Claude Code user settings file
//! (`dalo mcp sync`). Each write reads the file, changes it and replaces it.
//! [`acquire`] serializes these writes between Dalo processes with an
//! exclusive `flock` on a read-only handle of the destination's parent
//! directory. The lock location follows from the destination alone: there is
//! no lock file, no lock directory and no environment variable, so every
//! process of the user agrees on it whatever store, `HOME` or `XDG_*`
//! directory it uses. The canonical directory is locked, so aliases of one
//! destination (a symlinked parent) share the lock. Two destinations in one
//! directory serialize, which is accepted because the writes are short.
//!
//! **Missing parent.** When the parent does not exist yet, the nearest
//! existing ancestor is locked. After each lock the holder resolves the
//! nearest existing ancestor again and requires it to be the locked
//! directory (same device and inode); otherwise the directory was removed or
//! replaced, or a nearer one appeared while waiting, and it starts over. A
//! writer that created the parent, or finds it created by someone else,
//! calls [`DestinationLock::lock_parent`] before its first comparison, write
//! or removal of the destination. Locks are always taken ancestor first and
//! every attempt is bounded, so no wait cycle can form.
//!
//! **Contention.** A busy lock, and a restart after a changed directory (one
//! removed or replaced between resolving and locking it), is retried along
//! the destination lock's short retry ladder. A lock
//! still busy, or a directory still changing, after the ladder does not fail
//! the write: the guard holds no lock and carries a [`LockWarning`] naming
//! the destination and the cause. The holder cannot be identified (a
//! directory lock needs only read access, so another local user can hold
//! it), and both writers compare the destination with what they read right
//! before they replace it, which stays the protection.
//!
//! **File systems without directory locks.** When the lock call on the
//! handle fails with an error that means the file system cannot take the
//! lock (see [`unsupported`]), the guard holds no lock and carries a warning,
//! too. Every other lock error, and every error from resolving, opening or
//! checking the directory, fails with an error naming the destination, except
//! that a directory found gone or no longer a directory when it is opened
//! right after resolving it restarts the attempt as a changed directory.
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::io::Errno;

use crate::store_io;
use std::time::Duration;

/// Retry delays for a short native settings transaction.
const DESTINATION_LOCK_RETRY_DELAYS: [Duration; 7] = [
    Duration::ZERO,
    Duration::from_millis(25),
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
];

/// Why a guard holds no lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unlocked {
    /// The lock was still busy after the retry ladder.
    Busy,
    /// The directory to lock was still being removed or replaced after the
    /// retry ladder.
    Changing,
    /// The file system does not support the lock.
    Unsupported,
}

/// The warning of a guard that holds no lock: the destination is written
/// without the lock, protected only by the writer's check for concurrent
/// changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockWarning {
    /// The destination as the caller named it.
    destination: PathBuf,
    reason: Unlocked,
}

impl LockWarning {
    /// The destination as the caller named it.
    pub(crate) fn destination(&self) -> &Path {
        &self.destination
    }
}

impl fmt::Display for LockWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.reason {
            Unlocked::Busy => "the lock on its directory was still busy after the retries",
            Unlocked::Changing => {
                "its directory was still being removed or replaced after the retries"
            }
            Unlocked::Unsupported => "its file system does not support directory locks",
        };
        write!(
            f,
            "native settings file `{}` was written without its lock: {reason}; \
             the check for concurrent changes still applied",
            self.destination.display()
        )
    }
}

/// A locked directory handle. Dropping it releases the lock.
struct Held {
    directory: File,
    /// Whether the locked directory is the destination's parent, not a
    /// farther ancestor.
    parent: bool,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.directory.unlock();
    }
}

/// The lock of one native settings destination. Both writers keep it
/// through verification and recovery; it releases on drop.
pub(crate) struct DestinationLock {
    /// The destination as the caller named it, for messages.
    destination: PathBuf,
    /// The absolute, not canonicalized, parent directory of the destination.
    parent: PathBuf,
    /// `None` once the guard holds no lock; then `warning` says why.
    held: Option<Held>,
    warning: Option<LockWarning>,
}

impl DestinationLock {
    /// Locks the destination's parent when the held lock is on a farther
    /// ancestor, with the same retry ladder, identity check and error
    /// classification as [`acquire`]. The ancestor lock is released only
    /// after the parent's is held. Nothing happens while the parent is still
    /// missing, when the lock is already on the parent, or when the guard
    /// holds no lock: an unlocked guard stays unlocked, so it reports one
    /// warning.
    pub(crate) fn lock_parent(&mut self) -> io::Result<()> {
        let Some(held) = &mut self.held else {
            return Ok(());
        };
        if held.parent {
            return Ok(());
        }
        // A parent that resolves to the locked directory (a symlink to the
        // ancestor) is already locked; a second handle would conflict with it.
        if let (Ok(parent), Ok(locked)) = (fs::metadata(&self.parent), held.directory.metadata())
            && same_file(&parent, &locked)
        {
            held.parent = true;
            return Ok(());
        }
        match lock_with_retries(&self.destination, &self.parent, true)? {
            Outcome::Locked(held) => self.held = Some(held),
            Outcome::NoParent => {}
            Outcome::Unlocked(reason) => self.unlock(reason),
        }
        Ok(())
    }

    /// The warning of a guard that holds no lock.
    pub(crate) fn warning(&self) -> Option<&LockWarning> {
        self.warning.as_ref()
    }

    fn unlock(&mut self, reason: Unlocked) {
        self.held = None;
        self.warning = Some(LockWarning {
            destination: self.destination.clone(),
            reason,
        });
    }

    /// Whether the guard holds a lock on the parent (`Some(true)`), on a
    /// farther ancestor (`Some(false)`) or none at all (`None`).
    #[cfg(test)]
    fn locked_on_parent(&self) -> Option<bool> {
        self.held.as_ref().map(|held| held.parent)
    }
}

/// Locks the native settings destination `path`: its parent directory, or
/// the nearest existing ancestor while the parent is missing (see the module
/// documentation). Errors name the destination.
pub(crate) fn acquire(path: &Path) -> io::Result<DestinationLock> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| failure(path, "resolve the current directory for", &error))?
            .join(path)
    };
    let parent = absolute
        .parent()
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "cannot lock native settings file `{}`: it has no parent directory",
                    path.display()
                ),
            )
        })?
        .to_path_buf();
    let mut lock = DestinationLock {
        destination: path.to_path_buf(),
        parent,
        held: None,
        warning: None,
    };
    match lock_with_retries(&lock.destination, &lock.parent, false)? {
        Outcome::Locked(held) => lock.held = Some(held),
        Outcome::Unlocked(reason) => lock.unlock(reason),
        Outcome::NoParent => unreachable!("only `lock_parent` asks for the parent alone"),
    }
    Ok(lock)
}

/// The result of the retry ladder.
enum Outcome {
    Locked(Held),
    Unlocked(Unlocked),
    /// Only for the parent alone: the parent does not exist.
    NoParent,
}

/// The result of one attempt.
enum Attempt {
    Locked(Held),
    Busy,
    /// The locked directory is no longer the nearest existing ancestor.
    Changed,
    Unsupported,
    NoParent,
}

fn lock_with_retries(destination: &Path, parent: &Path, parent_only: bool) -> io::Result<Outcome> {
    // The cause of the last unsuccessful attempt names the warning when the
    // ladder runs out.
    let mut last = Unlocked::Busy;
    let outcome = store_io::retry_lock(&DESTINATION_LOCK_RETRY_DELAYS, || -> io::Result<_> {
        Ok(match attempt(destination, parent, parent_only)? {
            Attempt::Locked(held) => Some(Outcome::Locked(held)),
            Attempt::Unsupported => Some(Outcome::Unlocked(Unlocked::Unsupported)),
            Attempt::NoParent => Some(Outcome::NoParent),
            Attempt::Busy => {
                last = Unlocked::Busy;
                None
            }
            Attempt::Changed => {
                last = Unlocked::Changing;
                None
            }
        })
    })?;
    Ok(outcome.unwrap_or(Outcome::Unlocked(last)))
}

/// Locks the nearest existing ancestor of `parent` (with `parent_only`, the
/// parent itself) once, then checks that it still is that directory.
fn attempt(destination: &Path, parent: &Path, parent_only: bool) -> io::Result<Attempt> {
    let nearest = nearest_existing(parent)
        .map_err(|error| failure(destination, "resolve the parent of", &error))?;
    let is_parent = nearest.is_parent;
    if parent_only && !is_parent {
        return Ok(Attempt::NoParent);
    }
    #[cfg(test)]
    BEFORE_OPEN.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook();
        }
    });
    let directory = match open_directory(&nearest.path) {
        Ok(directory) => directory,
        // The directory was removed, or replaced by a file, after it was
        // resolved: resolve again. A file that stays in its place fails the
        // next resolution.
        Err(error) if vanished(&error) => return Ok(Attempt::Changed),
        Err(error) => return Err(failure(destination, "open the directory of", &error)),
    };
    match lock_once(&directory) {
        Ok(true) => {}
        Ok(false) => return Ok(Attempt::Busy),
        Err(error) if unsupported(&error) => return Ok(Attempt::Unsupported),
        Err(error) => return Err(failure(destination, "lock the directory of", &error)),
    }
    let held = Held {
        directory,
        parent: is_parent,
    };
    #[cfg(test)]
    AFTER_LOCK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook();
        }
    });
    let check = |error: io::Error| failure(destination, "check the directory of", &error);
    let current = nearest_existing(parent).map_err(check)?;
    let locked = held.directory.metadata().map_err(check)?;
    if current.is_parent == is_parent && same_file(&current.metadata, &locked) {
        Ok(Attempt::Locked(held))
    } else {
        Ok(Attempt::Changed)
    }
}

/// The nearest existing ancestor of a destination's parent.
struct Nearest {
    /// The canonical path.
    path: PathBuf,
    /// Whether it is the parent itself.
    is_parent: bool,
    metadata: fs::Metadata,
}

/// The canonical nearest existing ancestor of `parent`, `parent` included.
/// Only a missing directory moves up; a file in a directory's position and
/// every other error (no permission) fail.
fn nearest_existing(parent: &Path) -> io::Result<Nearest> {
    let mut directory = parent;
    loop {
        let resolved = fs::canonicalize(directory)
            .and_then(|path| fs::metadata(&path).map(|metadata| (path, metadata)));
        match resolved {
            Ok((_, metadata)) if !metadata.is_dir() => {
                return Err(io::Error::from_raw_os_error(Errno::NOTDIR.raw_os_error()));
            }
            Ok((path, metadata)) => {
                return Ok(Nearest {
                    path,
                    is_parent: directory == parent,
                    metadata,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                directory = directory.parent().ok_or(error)?;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Whether opening a directory that was just resolved failed because it is
/// gone (`ENOENT`) or no longer a directory (`ENOTDIR`).
fn vanished(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Opens `path` read-only as a directory (`O_DIRECTORY`, never a path-only
/// handle), so a file in its place fails at once.
fn open_directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::DIRECTORY.bits() as i32)
        .open(path)
}

fn same_file(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    left.dev() == right.dev() && left.ino() == right.ino()
}

/// One non-blocking exclusive lock call: `Ok(false)` when it is busy.
fn lock_once(directory: &File) -> io::Result<bool> {
    #[cfg(test)]
    if let Some(errno) = FORCED_LOCK_ERROR.with(std::cell::Cell::get) {
        return Err(io::Error::from_raw_os_error(errno.raw_os_error()));
    }
    store_io::try_lock(directory)
}

/// Whether a failed lock call on a directory handle that was just opened
/// means that the file system cannot take the lock, so the write proceeds
/// unlocked with a warning. A closed list of error numbers:
///
/// - `EBADF`: NFS and SMB clients implement `flock` with byte-range locks,
///   and an exclusive one needs a handle open for writing, which a directory
///   handle never is. The handle was just opened, so it cannot mean a
///   closed descriptor here.
/// - `ENOLCK`: no lock manager answers (an NFS mount without `lockd`), or
///   the kernel's lock table is full.
/// - `EOPNOTSUPP` and `ENOTSUP`: the file system has no `flock` support.
///
/// Every other error fails the write.
fn unsupported(error: &io::Error) -> bool {
    error
        .raw_os_error()
        .map(Errno::from_raw_os_error)
        .is_some_and(|errno| {
            [Errno::BADF, Errno::NOLCK, Errno::OPNOTSUPP, Errno::NOTSUP].contains(&errno)
        })
}

/// An error that names the destination and keeps the kind of `error`.
fn failure(destination: &Path, operation: &str, error: &io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!(
            "cannot {operation} native settings file `{}` to lock it: {error}",
            destination.display()
        ),
    )
}

#[cfg(test)]
thread_local! {
    /// The error every lock call of this thread fails with, see
    /// [`force_lock_error`].
    static FORCED_LOCK_ERROR: std::cell::Cell<Option<Errno>> = const { std::cell::Cell::new(None) };
    /// Runs on this thread right after a lock is taken, before the identity
    /// check.
    static AFTER_LOCK: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
    /// Runs on this thread right after the directory to lock is resolved,
    /// before it is opened.
    static BEFORE_OPEN: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Makes every lock call of the current thread fail with `errno` until the
/// returned value is dropped. Test builds only: no runtime switch can skip
/// the lock in a release binary.
#[cfg(test)]
pub(crate) fn force_lock_error(errno: Errno) -> ForcedLockError {
    ForcedLockError(FORCED_LOCK_ERROR.with(|forced| forced.replace(Some(errno))))
}

/// Restores the previous forced lock error on drop.
#[cfg(test)]
pub(crate) struct ForcedLockError(Option<Errno>);

#[cfg(test)]
impl Drop for ForcedLockError {
    fn drop(&mut self) {
        FORCED_LOCK_ERROR.with(|forced| forced.set(self.0));
    }
}

/// Whether another handle holds the lock on the directory of `destination`,
/// checked with one non-blocking attempt.
#[cfg(test)]
pub(crate) fn parent_is_locked(destination: &Path) -> bool {
    let directory = open_directory(destination.parent().unwrap()).unwrap();
    !store_io::try_lock(&directory).unwrap()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    fn after_lock(hook: impl FnMut() + 'static) {
        AFTER_LOCK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    fn clear_after_lock() {
        AFTER_LOCK.with(|slot| *slot.borrow_mut() = None);
    }

    fn before_open(hook: impl FnMut() + 'static) {
        BEFORE_OPEN.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    fn clear_before_open() {
        BEFORE_OPEN.with(|slot| *slot.borrow_mut() = None);
    }

    #[test]
    fn two_handles_for_one_destination_exclude_each_other_and_drop_releases() {
        let temp = tempfile::tempdir().unwrap();
        let settings = temp.path().join("settings.json");
        let guard = acquire(&settings).unwrap();
        assert_eq!(guard.locked_on_parent(), Some(true));
        assert!(guard.warning().is_none());
        assert!(parent_is_locked(&settings));
        drop(guard);
        assert!(!parent_is_locked(&settings));
    }

    #[test]
    fn aliases_of_a_destination_share_the_lock_through_a_symlinked_parent() {
        let temp = tempfile::tempdir().unwrap();
        let actual = temp.path().join("actual");
        let alias = temp.path().join("alias");
        fs::create_dir(&actual).unwrap();
        std::os::unix::fs::symlink(&actual, &alias).unwrap();
        let _guard = acquire(&alias.join("settings.json")).unwrap();
        assert!(parent_is_locked(&actual.join("settings.json")));
    }

    #[test]
    fn contention_waits_for_the_release() {
        let temp = tempfile::tempdir().unwrap();
        let settings = temp.path().join("settings.json");
        let guard = acquire(&settings).unwrap();
        let (sender, receiver) = mpsc::channel();
        let waiter = thread::spawn(move || {
            sender.send(()).unwrap();
            let lock = acquire(&settings).unwrap();
            (lock.locked_on_parent(), lock.warning().cloned())
        });
        receiver.recv().unwrap();
        thread::sleep(Duration::from_millis(60));
        drop(guard);
        let (locked, warning) = waiter.join().unwrap();
        assert_eq!(locked, Some(true));
        assert_eq!(warning, None);
    }

    #[test]
    fn a_lock_still_busy_after_the_retries_yields_an_unlocked_guard_with_one_warning() {
        let temp = tempfile::tempdir().unwrap();
        let settings = temp.path().join("settings.json");
        let _holder = acquire(&settings).unwrap();
        let mut waiter = acquire(&settings).unwrap();
        assert_eq!(waiter.locked_on_parent(), None);
        let warning = waiter.warning().unwrap().to_string();
        assert!(
            warning.contains(&settings.display().to_string()),
            "{warning}"
        );
        assert!(warning.contains("still busy"), "{warning}");
        // An unlocked guard stays unlocked and keeps its one warning.
        waiter.lock_parent().unwrap();
        assert_eq!(waiter.locked_on_parent(), None);
        assert_eq!(waiter.warning().unwrap().to_string(), warning);
    }

    #[test]
    fn a_missing_parent_locks_the_ancestor_and_then_the_created_directory() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("claude");
        let settings = parent.join("settings.json");
        let mut guard = acquire(&settings).unwrap();
        assert_eq!(guard.locked_on_parent(), Some(false));
        assert!(parent_is_locked(&parent), "the ancestor is locked");
        // Nothing to lock while the parent is still missing.
        guard.lock_parent().unwrap();
        assert_eq!(guard.locked_on_parent(), Some(false));
        fs::create_dir(&parent).unwrap();
        guard.lock_parent().unwrap();
        assert_eq!(guard.locked_on_parent(), Some(true));
        assert!(parent_is_locked(&settings), "the parent is locked");
        assert!(!parent_is_locked(&parent), "the ancestor is released");
        assert!(guard.warning().is_none());
    }

    #[test]
    fn a_holder_whose_parent_appears_after_acquire_locks_it_before_replacing() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("claude");
        let settings = parent.join("settings.json");
        let mut guard = acquire(&settings).unwrap();
        assert_eq!(guard.locked_on_parent(), Some(false));
        // Another writer creates the parent and a file to replace.
        fs::create_dir(&parent).unwrap();
        fs::write(&settings, "{}").unwrap();
        assert!(!parent_is_locked(&settings), "not yet locked");
        guard.lock_parent().unwrap();
        assert!(parent_is_locked(&settings));
        // A second writer of the existing file now waits for the parent.
        let second = acquire(&settings).unwrap();
        assert_eq!(second.locked_on_parent(), None);
        assert!(second.warning().is_some());
    }

    #[test]
    fn a_waiter_whose_ancestor_gains_a_nearer_directory_restarts_on_it() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("claude");
        let settings = parent.join("settings.json");
        let created = parent.clone();
        let mut once = true;
        after_lock(move || {
            if std::mem::take(&mut once) {
                fs::create_dir(&created).unwrap();
            }
        });
        let guard = acquire(&settings);
        clear_after_lock();
        let guard = guard.unwrap();
        assert_eq!(guard.locked_on_parent(), Some(true));
        assert!(parent_is_locked(&settings));
        assert!(!parent_is_locked(&parent));
    }

    #[test]
    fn a_removed_directory_makes_a_waiter_start_over_on_the_ancestor() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("claude");
        fs::create_dir(&parent).unwrap();
        let settings = parent.join("settings.json");
        let removed = parent.clone();
        let mut once = true;
        after_lock(move || {
            if std::mem::take(&mut once) {
                fs::remove_dir(&removed).unwrap();
            }
        });
        let guard = acquire(&settings);
        clear_after_lock();
        let guard = guard.unwrap();
        assert_eq!(guard.locked_on_parent(), Some(false));
        assert!(parent_is_locked(&parent), "the ancestor is locked");
    }

    #[test]
    fn a_directory_removed_before_it_is_opened_makes_the_attempt_start_over() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("claude");
        fs::create_dir(&parent).unwrap();
        let settings = parent.join("settings.json");
        let removed = parent.clone();
        let mut once = true;
        before_open(move || {
            if std::mem::take(&mut once) {
                fs::remove_dir(&removed).unwrap();
            }
        });
        let guard = acquire(&settings);
        clear_before_open();
        let guard = guard.unwrap();
        assert_eq!(guard.locked_on_parent(), Some(false));
        assert!(guard.warning().is_none());
        assert!(parent_is_locked(&parent), "the ancestor is locked");
    }

    #[test]
    fn a_directory_replaced_by_a_file_before_it_is_opened_fails_on_the_next_resolution() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("claude");
        fs::create_dir(&parent).unwrap();
        let settings = parent.join("settings.json");
        let replaced = parent.clone();
        let mut once = true;
        before_open(move || {
            if std::mem::take(&mut once) {
                fs::remove_dir(&replaced).unwrap();
                fs::write(&replaced, "CANARY").unwrap();
            }
        });
        let result = acquire(&settings);
        clear_before_open();
        let error = result.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotADirectory, "{error}");
        assert!(
            error.to_string().contains(&settings.display().to_string()),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&parent).unwrap(), "CANARY");
    }

    #[test]
    fn a_directory_still_changing_after_the_retries_warns_without_claiming_busy() {
        let temp = tempfile::tempdir().unwrap();
        let toggled = temp.path().join("claude");
        let settings = toggled.join("settings.json");
        // Every attempt finds another nearest directory after locking.
        after_lock(move || {
            if toggled.exists() {
                fs::remove_dir(&toggled).unwrap();
            } else {
                fs::create_dir(&toggled).unwrap();
            }
        });
        let guard = acquire(&settings);
        clear_after_lock();
        let guard = guard.unwrap();
        assert_eq!(guard.locked_on_parent(), None);
        let warning = guard.warning().unwrap().to_string();
        assert!(
            warning.contains(&settings.display().to_string()),
            "{warning}"
        );
        assert!(warning.contains("removed or replaced"), "{warning}");
        assert!(!warning.contains("busy"), "{warning}");
    }

    #[test]
    fn the_error_classification_is_a_closed_list() {
        for errno in [Errno::BADF, Errno::NOLCK, Errno::OPNOTSUPP, Errno::NOTSUP] {
            let error = io::Error::from_raw_os_error(errno.raw_os_error());
            assert!(unsupported(&error), "{errno:?}");
        }
        for errno in [
            Errno::ACCESS,
            Errno::NOENT,
            Errno::NOTDIR,
            Errno::IO,
            Errno::INTR,
            Errno::PERM,
            Errno::INVAL,
        ] {
            let error = io::Error::from_raw_os_error(errno.raw_os_error());
            assert!(!unsupported(&error), "{errno:?}");
        }
        assert!(!unsupported(&io::Error::other("no errno")));
    }

    #[test]
    fn an_unsupported_lock_yields_an_unlocked_guard_and_other_errors_fail() {
        let temp = tempfile::tempdir().unwrap();
        let settings = temp.path().join("settings.json");
        {
            let _forced = force_lock_error(Errno::OPNOTSUPP);
            let guard = acquire(&settings).unwrap();
            assert_eq!(guard.locked_on_parent(), None);
            let warning = guard.warning().unwrap().to_string();
            assert!(
                warning.contains(&settings.display().to_string()),
                "{warning}"
            );
            assert!(warning.contains("does not support"), "{warning}");
        }
        {
            let _forced = force_lock_error(Errno::IO);
            let error = acquire(&settings).err().unwrap();
            assert!(
                error.to_string().contains(&settings.display().to_string()),
                "{error}"
            );
        }
        // The override ends with its guard.
        assert_eq!(acquire(&settings).unwrap().locked_on_parent(), Some(true));
    }

    #[test]
    fn an_open_error_names_the_destination() {
        let temp = tempfile::tempdir().unwrap();
        // A file in the parent's position fails at once.
        let file = temp.path().join("plain");
        fs::write(&file, "CANARY").unwrap();
        let settings = file.join("settings.json");
        let error = acquire(&settings).err().unwrap();
        assert!(
            error.to_string().contains(&settings.display().to_string()),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "CANARY");

        // A directory that cannot be opened for reading fails, too.
        use std::os::unix::fs::PermissionsExt;
        let closed = temp.path().join("closed");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o300)).unwrap();
        let result = acquire(&closed.join("settings.json"));
        let readable = File::open(&closed).is_ok();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        if readable {
            return; // a privileged user reads the directory anyway
        }
        let error = result.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            error.to_string().contains("closed/settings.json"),
            "{error}"
        );
    }
}
