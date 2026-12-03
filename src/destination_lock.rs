//! Serialization for native settings read/modify/write transactions.
//!
//! Lock files live in a private, user-owned directory, never in a shared
//! temporary directory another local user could pre-create:
//!
//! 1. `$XDG_RUNTIME_DIR/dalo/destination-locks` when `XDG_RUNTIME_DIR` is an
//!    absolute path to a real directory owned by the current user without
//!    group or other access. Every store of the user agrees on it, so the Dalo
//!    hook writer and the Dalo MCP settings writer serialize across stores.
//! 2. Otherwise `<store>/destination-locks` inside the caller's store. Writers
//!    of the same store still serialize; writers of different stores rely on
//!    their compare-and-swap and drift checks of the destination.
//!
//! The lock directory must be a real directory (not a symlink) owned by the
//! current user without group or other access. Anything else fails closed with
//! an error naming the directory, so a blocked lock never silently degrades.
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The lock directory below the fallback store root.
pub(crate) const STORE_DIRECTORY: &str = "destination-locks";

fn identity(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = path.parent().ok_or(error)?;
            Ok(identity(parent)?.join(
                path.file_name()
                    .ok_or_else(|| io::Error::other("missing destination name"))?,
            ))
        }
        Err(error) => Err(error),
    }
}

/// The persistent lock inode is separate from the atomically replaced file.
/// Both writers keep this handle through verification and recovery. Contention
/// refuses the operation; callers may retry from a fresh read/plan.
pub(crate) struct DestinationLock(File);

impl Drop for DestinationLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn unsafe_directory(path: &Path, reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "unsafe destination lock directory `{}`: {reason}; it must be a real directory owned by the current user with mode 0700",
            path.display()
        ),
    )
}

/// Checks that `path` is a real directory owned by the current user without
/// group or other access.
fn check_private_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Err(unsafe_directory(path, "it is a symlink"));
    }
    if !metadata.is_dir() {
        return Err(unsafe_directory(path, "it is not a directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != rustix::process::geteuid().as_raw() {
            return Err(unsafe_directory(path, "it is owned by another user"));
        }
        if metadata.mode() & 0o077 != 0 {
            return Err(unsafe_directory(path, "it grants group or other access"));
        }
    }
    Ok(())
}

/// Creates `path` (one level) with mode 0700 unless it exists, then checks it.
fn ensure_private_directory(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    check_private_directory(path)
}

/// Resolves and prepares the lock directory (see the module documentation).
fn lock_root(runtime_dir: Option<OsString>, store_root: &Path) -> io::Result<PathBuf> {
    if let Some(runtime) = runtime_dir
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        && check_private_directory(&runtime).is_ok()
    {
        let dalo = runtime.join("dalo");
        ensure_private_directory(&dalo)?;
        let root = dalo.join("destination-locks");
        ensure_private_directory(&root)?;
        return Ok(root);
    }
    let root = store_root.join(STORE_DIRECTORY);
    ensure_private_directory(&root)?;
    Ok(root)
}

/// Locks the native settings destination `path`. `store_root` is the
/// caller's store, the fallback lock location.
pub(crate) fn acquire(path: &Path, store_root: &Path) -> io::Result<DestinationLock> {
    acquire_in(path, store_root, std::env::var_os("XDG_RUNTIME_DIR"))
}

fn acquire_in(
    path: &Path,
    store_root: &Path,
    runtime_dir: Option<OsString>,
) -> io::Result<DestinationLock> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let destination = identity(&absolute)?;
    let root = lock_root(runtime_dir, store_root)?;
    let hash: String = Sha256::digest(destination.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let lock_path = root.join(hash);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    if fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
        return Err(io::Error::other("unsafe destination lock file"));
    }
    let file = options.open(&lock_path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("unsafe destination lock file"));
    }
    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            "native settings destination is locked; retry",
        ),
        fs::TryLockError::Error(error) => error,
    })?;
    Ok(DestinationLock(file))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn private(path: &Path) {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn aliases_of_a_missing_destination_share_the_lock_and_drop_releases_it() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        private(&store);
        let actual = temp.path().join("actual");
        let alias = temp.path().join("alias");
        fs::create_dir(&actual).unwrap();
        std::os::unix::fs::symlink(&actual, &alias).unwrap();
        let guard = acquire_in(&actual.join("settings.json"), &store, None).unwrap();
        let error = match acquire_in(&alias.join("settings.json"), &store, None) {
            Ok(_) => panic!("the alias must be locked"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        drop(guard);
        let _retry = acquire_in(&alias.join("settings.json"), &store, None).unwrap();
    }

    #[test]
    fn without_a_runtime_dir_the_lock_lives_in_the_store() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        private(&store);
        let _guard = acquire_in(&temp.path().join("settings.json"), &store, None).unwrap();
        let root = store.join(STORE_DIRECTORY);
        let metadata = fs::symlink_metadata(&root).unwrap();
        assert!(metadata.is_dir());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }

    #[test]
    fn a_private_runtime_dir_is_shared_by_every_store() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path().join("runtime");
        private(&runtime);
        let (one, two) = (temp.path().join("one"), temp.path().join("two"));
        private(&one);
        private(&two);
        let settings = temp.path().join("settings.json");
        let _guard = acquire_in(&settings, &one, Some(runtime.clone().into())).unwrap();
        let error = match acquire_in(&settings, &two, Some(runtime.clone().into())) {
            Ok(_) => panic!("another store must see the same lock"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(runtime.join("dalo/destination-locks").is_dir());
        assert!(!one.join(STORE_DIRECTORY).exists());
    }

    #[test]
    fn an_unsafe_runtime_dir_falls_back_to_the_store() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o777)).unwrap();
        let store = temp.path().join("store");
        private(&store);
        let settings = temp.path().join("settings.json");
        let candidates: [Option<OsString>; 3] = [
            Some(runtime.clone().into()),
            Some("relative".into()),
            Some("".into()),
        ];
        for candidate in candidates {
            drop(acquire_in(&settings, &store, candidate).unwrap());
        }
        assert!(!runtime.join("dalo").exists());
        assert!(store.join(STORE_DIRECTORY).is_dir());
    }

    #[test]
    fn a_symlinked_or_shared_lock_directory_fails_closed() {
        let temp = tempfile::tempdir().unwrap();
        let settings = temp.path().join("settings.json");

        let linked = temp.path().join("linked");
        private(&linked);
        let elsewhere = temp.path().join("elsewhere");
        private(&elsewhere);
        std::os::unix::fs::symlink(&elsewhere, linked.join(STORE_DIRECTORY)).unwrap();
        let error = acquire_in(&settings, &linked, None).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("symlink"), "{error}");
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);

        let shared = temp.path().join("shared");
        private(&shared);
        let root = shared.join(STORE_DIRECTORY);
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o777)).unwrap();
        let error = acquire_in(&settings, &shared, None).err().unwrap();
        assert!(error.to_string().contains("group or other"), "{error}");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }
}
