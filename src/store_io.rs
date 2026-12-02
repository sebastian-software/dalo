//! File primitives shared by the Dalo and MCP stores.

use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

use tempfile::NamedTempFile;

pub(crate) fn try_lock(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

pub(crate) fn retry_lock<T, E>(
    delays: &[Duration],
    mut attempt: impl FnMut() -> Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    for delay in delays {
        if !delay.is_zero() {
            thread::sleep(*delay);
        }
        if let Some(lock) = attempt()? {
            return Ok(Some(lock));
        }
    }
    Ok(None)
}

pub(crate) enum Persist {
    Replace,
    NoClobber,
}

/// Publish a synced file in the same directory. The inner result reports
/// directory sync separately because publication has already happened.
pub(crate) fn write_atomic<E>(
    path: &Path,
    bytes: &[u8],
    mode: Option<u32>,
    persist: Persist,
    before_persist: impl FnOnce(&Path) -> Result<(), E>,
    io_error: impl Fn(io::Error) -> E,
) -> Result<io::Result<()>, E> {
    use std::os::unix::fs::PermissionsExt;

    let parent = path.parent().unwrap_or(Path::new("."));
    let mut temp = NamedTempFile::new_in(parent).map_err(&io_error)?;
    temp.write_all(bytes).map_err(&io_error)?;
    temp.flush().map_err(&io_error)?;
    if let Some(mode) = mode {
        temp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(mode & 0o7777))
            .map_err(&io_error)?;
    }
    temp.as_file().sync_all().map_err(&io_error)?;
    before_persist(temp.path())?;
    match persist {
        Persist::Replace => temp.persist(path),
        Persist::NoClobber => temp.persist_noclobber(path),
    }
    .map_err(|error| io_error(error.error))?;
    Ok(sync_directory(parent))
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}
