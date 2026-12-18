//! File primitives shared by the Dalo and MCP stores.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

use tempfile::NamedTempFile;

use crate::error::{DaloError, DaloResult};

pub(crate) const DIR_MODE: u32 = 0o700;
pub(crate) const FILE_MODE: u32 = 0o600;

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(DIR_MODE).create(path)
}

pub(crate) fn open_store_lock(path: &Path, writable: bool) -> DaloResult<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let owner = rustix::process::geteuid().as_raw();
    match fs::symlink_metadata(path) {
        Ok(metadata) => verify_store_lock(path, &metadata, owner)?,
        Err(error) if writable && error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let mut options = OpenOptions::new();
    options.read(true);
    if writable {
        options.write(true).create(true).mode(FILE_MODE);
    }
    no_follow(&mut options, true);
    let file = options.open(path).map_err(|error| {
        if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
            DaloError::UnsafeStoreLock {
                path: path.to_path_buf(),
                reason: "expected a regular file",
            }
        } else if let Ok(metadata) = fs::symlink_metadata(path)
            && let Err(unsafe_lock) = verify_store_lock(path, &metadata, owner)
        {
            unsafe_lock
        } else {
            error.into()
        }
    })?;
    verify_store_lock(path, &file.metadata()?, owner)?;
    Ok(file)
}

pub(crate) fn verify_store_lock(
    path: &Path,
    metadata: &fs::Metadata,
    owner: u32,
) -> DaloResult<()> {
    use std::os::unix::fs::MetadataExt;

    let reason = if !metadata.is_file() {
        "expected a regular file"
    } else if metadata.uid() != owner {
        "file is owned by another user"
    } else if metadata.nlink() != 1 {
        "expected a file with one hard link"
    } else {
        return Ok(());
    };
    Err(DaloError::UnsafeStoreLock {
        path: path.to_path_buf(),
        reason,
    })
}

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

/// Reads a file as UTF-8 text, following symlinks but never blocking on a
/// FIFO or another special file: the open is nonblocking (`O_NONBLOCK`),
/// and the type is checked through the opened handle before reading.
pub(crate) fn read_regular_text(path: &Path) -> io::Result<String> {
    use std::io::Read;

    let mut content = String::new();
    open_regular(path)?.read_to_string(&mut content)?;
    Ok(content)
}

/// Reads a file's bytes like [`read_regular_text`]: following symlinks, but
/// never blocking on a FIFO or another special file.
pub(crate) fn read_regular_bytes(path: &Path) -> io::Result<Vec<u8>> {
    use std::io::Read;

    let mut bytes = Vec::new();
    open_regular(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn open_regular(path: &Path) -> io::Result<File> {
    use rustix::fs::OFlags;
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(OFlags::NONBLOCK.bits().cast_signed());
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(file)
}

/// Makes an open fail on a symlink in the last path component
/// (`O_NOFOLLOW`) and, with `nonblocking`, return at once on a FIFO instead
/// of waiting for a writer (`O_NONBLOCK`). Regular files ignore
/// `O_NONBLOCK`.
pub(crate) fn no_follow(options: &mut OpenOptions, nonblocking: bool) {
    use rustix::fs::OFlags;
    use std::os::unix::fs::OpenOptionsExt;
    let mut flags = OFlags::NOFOLLOW;
    if nonblocking {
        flags |= OFlags::NONBLOCK;
    }
    options.custom_flags(flags.bits().cast_signed());
}

/// Why [`read_regular_capped`] refused or failed to read a file.
#[derive(Debug)]
pub(crate) enum CappedReadError {
    /// The path is a symlink, a directory, a FIFO or another non-regular
    /// file.
    NotRegular,
    /// The file is larger than the cap.
    TooLarge,
    /// Any other I/O error (the file is missing, unreadable, ...).
    Io(io::Error),
}

/// Reads a regular file of at most `max` bytes, without following a final
/// symlink (`O_NOFOLLOW`) and without blocking on a FIFO (`O_NONBLOCK`).
/// The type and size are re-checked through the opened handle and the read
/// is capped, so a file swapped or grown after a first check is still
/// caught. The same open is used for definition files and for repository
/// files of the harnesses (`.mcp.json`, `.codex/config.toml`).
pub(crate) fn read_regular_capped(
    path: &Path,
    max: u64,
) -> std::result::Result<Vec<u8>, CappedReadError> {
    use std::io::Read;
    let mut options = OpenOptions::new();
    options.read(true);
    no_follow(&mut options, true);
    let file = options.open(path).map_err(|error| {
        // A refused symlink or another non-regular entry is reported as
        // such; anything else (missing, unreadable) is an I/O error.
        if fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_file()) {
            CappedReadError::NotRegular
        } else {
            CappedReadError::Io(error)
        }
    })?;
    let metadata = file.metadata().map_err(CappedReadError::Io)?;
    if !metadata.is_file() {
        return Err(CappedReadError::NotRegular);
    }
    if metadata.len() > max {
        return Err(CappedReadError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(CappedReadError::Io)?;
    if bytes.len() as u64 > max {
        return Err(CappedReadError::TooLarge);
    }
    Ok(bytes)
}
