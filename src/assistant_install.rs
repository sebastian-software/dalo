//! Shared publication and rollback for receipt-verified assistant bundles.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub(crate) enum InstallStep<'a> {
    Backup(&'a Path, &'a Path),
    VerifyBackup(&'a Path),
    Publish(&'a Path, &'a Path),
    Restore(&'a Path, &'a Path),
}

pub(crate) enum InstallError<E> {
    Backup(E),
    Publish(E),
    Restore { failure: E, recovery: E },
}

/// Publish a staged bundle. The caller owns staging and cleanup, and must
/// retain the backup if rollback fails. Verify the moved tree before replacing
/// it because the live path could have changed since inspection.
pub(crate) fn install<E>(
    staging: &Path,
    target: &Path,
    backup: Option<&Path>,
    mut step: impl FnMut(InstallStep<'_>) -> Result<(), E>,
) -> Result<(), InstallError<E>> {
    let Some(backup) = backup else {
        return step(InstallStep::Publish(staging, target)).map_err(InstallError::Publish);
    };
    step(InstallStep::Backup(target, backup)).map_err(InstallError::Backup)?;
    let result = step(InstallStep::VerifyBackup(backup))
        .and_then(|()| step(InstallStep::Publish(staging, target)));
    if let Err(failure) = result {
        return match step(InstallStep::Restore(backup, target)) {
            Ok(()) => Err(InstallError::Publish(failure)),
            Err(recovery) => Err(InstallError::Restore { failure, recovery }),
        };
    }
    Ok(())
}

pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    // Checking for existence before rename can still overwrite a directory
    // created concurrently. The OS must enforce no replacement.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(io::Error::from)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "safe assistant publication from `{}` to `{}` requires Linux or macOS",
                from.display(),
                to.display()
            ),
        ))
    }
}

/// Writes the new file `name` (a relative path of `/`-separated parts)
/// below `root` and syncs it. Missing directories between `root` and the
/// file are created one by one; `root` itself never is, so a staging
/// directory that vanished fails the write (`NotFound`) instead of being
/// recreated, and an existing entry on the way must be a real directory.
pub(crate) fn write_file(root: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    if !is_real_dir(root) {
        return Err(io::ErrorKind::NotFound.into());
    }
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

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}
