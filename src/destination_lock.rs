//! Cross-store serialization for native settings read/modify/write transactions.
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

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

pub(crate) fn acquire(path: &Path) -> io::Result<DestinationLock> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let destination = identity(&absolute)?;
    #[cfg(unix)]
    let directory = format!(
        "dalo-destination-locks-{}",
        rustix::process::geteuid().as_raw()
    );
    #[cfg(not(unix))]
    let directory = "dalo-destination-locks";
    // Unix writers must agree even when launched with different TMPDIRs.
    #[cfg(unix)]
    let temporary_root = PathBuf::from("/tmp");
    #[cfg(not(unix))]
    let temporary_root = std::env::temp_dir();
    let root = temporary_root.join(directory);
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(&root)?;
    if !metadata.is_dir() {
        return Err(io::Error::other("unsafe destination lock directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != rustix::process::geteuid().as_raw() || metadata.mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "unsafe destination lock directory permissions",
            ));
        }
    }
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
    use super::*;

    #[test]
    fn aliases_of_a_missing_destination_share_the_lock_and_drop_releases_it() {
        let temp = tempfile::tempdir().unwrap();
        let actual = temp.path().join("actual");
        let alias = temp.path().join("alias");
        fs::create_dir(&actual).unwrap();
        std::os::unix::fs::symlink(&actual, &alias).unwrap();
        let guard = acquire(&actual.join("settings.json")).unwrap();
        let error = match acquire(&alias.join("settings.json")) {
            Ok(_) => panic!("the alias must be locked"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        drop(guard);
        let _retry = acquire(&alias.join("settings.json")).unwrap();
    }
}
