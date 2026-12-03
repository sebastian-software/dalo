//! Serialization for native settings read/modify/write transactions.
//!
//! Lock files live in a private, user-owned directory, never in a shared
//! temporary directory another local user could pre-create:
//!
//! 1. `$XDG_RUNTIME_DIR/dalo/destination-locks` when `XDG_RUNTIME_DIR` is an
//!    absolute path to a real directory owned by the current user without
//!    group or other access. Every store of the user agrees on it, so the Dalo
//!    hook writer and the Dalo MCP settings writer serialize across stores.
//! 2. Otherwise `${XDG_CACHE_HOME:-$HOME/.cache}/dalo/destination-locks`, the
//!    per-user cache Dalo already uses for update notices. It is shared by
//!    every store of the user too, so writers keep serializing across stores
//!    on systems without a runtime directory, such as macOS.
//! 3. Only without a usable `HOME` or `XDG_CACHE_HOME`, `<store>/destination-locks`
//!    inside the caller's store. Writers of the same store still serialize;
//!    writers of different stores rely on their compare-and-swap and drift
//!    checks of the destination.
//!
//! The lock directory must be a real directory (not a symlink) owned by the
//! current user without group or other access, and its `dalo` parent in the
//! runtime or cache directory must be a real directory owned by the current
//! user that nobody else can write. Anything else fails closed with an error
//! naming the directory, so a blocked lock never silently degrades.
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

/// Checks that `path` is a real directory owned by the current user that no
/// other user can write. Readable parents such as `~/.cache/dalo` qualify.
fn check_owned_directory(path: &Path) -> io::Result<()> {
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
        if metadata.mode() & 0o022 != 0 {
            return Err(unsafe_directory(path, "it is writable by group or other"));
        }
    }
    Ok(())
}

/// Creates the `dalo` parent (one level) unless it exists, then checks it.
fn ensure_owned_directory(path: &Path) -> io::Result<()> {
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
    check_owned_directory(path)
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

/// Where the lock directory may live, from the process environment.
#[derive(Clone, Debug, Default)]
struct LockEnvironment {
    runtime_dir: Option<OsString>,
    cache_home: Option<OsString>,
    home: Option<OsString>,
}

impl LockEnvironment {
    #[cfg(not(test))]
    fn from_process() -> Self {
        Self {
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR"),
            cache_home: std::env::var_os("XDG_CACHE_HOME"),
            home: std::env::var_os("HOME"),
        }
    }

    /// Unit tests never touch the real home: every caller in the test binary
    /// shares one private cache directory instead, so cross-store
    /// serialization stays observable.
    #[cfg(test)]
    fn from_process() -> Self {
        static CACHE: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let cache = CACHE.get_or_init(|| tempfile::tempdir().unwrap());
        Self {
            runtime_dir: None,
            cache_home: Some(cache.path().as_os_str().to_owned()),
            home: None,
        }
    }

    /// The user's cache directory, when it is stated as an absolute path.
    fn cache_dir(&self) -> Option<PathBuf> {
        let absolute = |value: &OsString| {
            let path = PathBuf::from(value);
            (!value.is_empty() && path.is_absolute()).then_some(path)
        };
        self.cache_home.as_ref().and_then(absolute).or_else(|| {
            self.home
                .as_ref()
                .and_then(absolute)
                .map(|home| home.join(".cache"))
        })
    }
}

/// Prepares `<base>/dalo/destination-locks` below a per-user directory.
fn shared_root(base: &Path) -> io::Result<PathBuf> {
    let dalo = base.join("dalo");
    ensure_owned_directory(&dalo)?;
    let root = dalo.join("destination-locks");
    ensure_private_directory(&root)?;
    Ok(root)
}

/// Resolves and prepares the lock directory (see the module documentation).
fn lock_root(environment: &LockEnvironment, store_root: &Path) -> io::Result<PathBuf> {
    if let Some(runtime) = environment
        .runtime_dir
        .clone()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        && check_private_directory(&runtime).is_ok()
    {
        return shared_root(&runtime);
    }
    if let Some(cache) = environment.cache_dir() {
        fs::create_dir_all(&cache)?;
        return shared_root(&cache);
    }
    let root = store_root.join(STORE_DIRECTORY);
    ensure_private_directory(&root)?;
    Ok(root)
}

/// Locks the native settings destination `path`. `store_root` is the
/// caller's store, the last-resort lock location.
pub(crate) fn acquire(path: &Path, store_root: &Path) -> io::Result<DestinationLock> {
    acquire_in(path, store_root, &LockEnvironment::from_process())
}

fn acquire_in(
    path: &Path,
    store_root: &Path,
    environment: &LockEnvironment,
) -> io::Result<DestinationLock> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let destination = identity(&absolute)?;
    let root = lock_root(environment, store_root)?;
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

    fn none() -> LockEnvironment {
        LockEnvironment::default()
    }

    fn runtime(path: &Path) -> LockEnvironment {
        LockEnvironment {
            runtime_dir: Some(path.as_os_str().to_owned()),
            ..LockEnvironment::default()
        }
    }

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
        let guard = acquire_in(&actual.join("settings.json"), &store, &none()).unwrap();
        let error = match acquire_in(&alias.join("settings.json"), &store, &none()) {
            Ok(_) => panic!("the alias must be locked"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        drop(guard);
        let _retry = acquire_in(&alias.join("settings.json"), &store, &none()).unwrap();
    }

    #[test]
    fn without_a_runtime_or_cache_dir_the_lock_lives_in_the_store() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        private(&store);
        let _guard = acquire_in(&temp.path().join("settings.json"), &store, &none()).unwrap();
        let root = store.join(STORE_DIRECTORY);
        let metadata = fs::symlink_metadata(&root).unwrap();
        assert!(metadata.is_dir());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }

    #[test]
    fn a_private_runtime_dir_is_shared_by_every_store() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime");
        private(&runtime_dir);
        let (one, two) = (temp.path().join("one"), temp.path().join("two"));
        private(&one);
        private(&two);
        let settings = temp.path().join("settings.json");
        let _guard = acquire_in(&settings, &one, &runtime(&runtime_dir)).unwrap();
        let error = match acquire_in(&settings, &two, &runtime(&runtime_dir)) {
            Ok(_) => panic!("another store must see the same lock"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(runtime_dir.join("dalo/destination-locks").is_dir());
        assert!(!one.join(STORE_DIRECTORY).exists());
    }

    #[test]
    fn without_a_runtime_dir_the_user_cache_is_shared_by_every_store() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        private(&home);
        let (one, two) = (temp.path().join("one"), temp.path().join("two"));
        private(&one);
        private(&two);
        let settings = temp.path().join("settings.json");
        let environment = LockEnvironment {
            home: Some(home.as_os_str().to_owned()),
            ..LockEnvironment::default()
        };
        let _guard = acquire_in(&settings, &one, &environment).unwrap();
        let error = match acquire_in(&settings, &two, &environment) {
            Ok(_) => panic!("another store must see the same lock"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        let root = home.join(".cache/dalo/destination-locks");
        assert_eq!(
            fs::symlink_metadata(&root).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(!one.join(STORE_DIRECTORY).exists());

        // An explicit cache home wins over HOME, and a writable `dalo`
        // parent another user could swap fails closed.
        let cache = temp.path().join("cache");
        private(&cache);
        fs::create_dir(cache.join("dalo")).unwrap();
        fs::set_permissions(cache.join("dalo"), fs::Permissions::from_mode(0o777)).unwrap();
        let environment = LockEnvironment {
            cache_home: Some(cache.as_os_str().to_owned()),
            home: Some(home.as_os_str().to_owned()),
            ..LockEnvironment::default()
        };
        let error = acquire_in(&temp.path().join("other.json"), &one, &environment)
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!cache.join("dalo/destination-locks").exists());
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
        let candidates: [OsString; 3] = [runtime.clone().into(), "relative".into(), "".into()];
        for candidate in candidates {
            let environment = LockEnvironment {
                runtime_dir: Some(candidate),
                ..LockEnvironment::default()
            };
            drop(acquire_in(&settings, &store, &environment).unwrap());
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
        let error = acquire_in(&settings, &linked, &none()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("symlink"), "{error}");
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);

        let shared = temp.path().join("shared");
        private(&shared);
        let root = shared.join(STORE_DIRECTORY);
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o777)).unwrap();
        let error = acquire_in(&settings, &shared, &none()).err().unwrap();
        assert!(error.to_string().contains("group or other"), "{error}");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }
}
