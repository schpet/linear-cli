//! The credentials store lock: one process at a time changes the credentials
//! file and its keyring entries, or refreshes an OAuth grant.
//!
//! The lock is an exclusive [`File::try_lock`] on `<target>.lock`, where
//! `<target>` is the credentials file after following a symlink, the file
//! that writes replace. The lock file is left in place.
use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::error::{Error, Failure, Result};
use crate::platform::private_file;

/// How often a held lock is tried again.
const POLL: Duration = Duration::from_millis(100);

/// The credentials file a write replaces: the file a symlink at `path`
/// points to, else `path` itself.
pub(crate) fn credentials_target(path: &Path) -> io::Result<PathBuf> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => std::fs::canonicalize(path),
        Ok(_) => Ok(path.to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path.to_owned()),
        Err(error) => Err(error),
    }
}

/// The lock file for the credentials file at `path`.
pub fn lock_path(path: &Path) -> io::Result<PathBuf> {
    let target = credentials_target(path)?;
    let mut name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_os_string();
    name.push(OsString::from(".lock"));
    Ok(target.with_file_name(name))
}

/// The held store lock, released when dropped (closing the file releases
/// it).
#[derive(Debug)]
pub struct StoreLock {
    _file: File,
}

impl StoreLock {
    /// How long [`StoreLock::acquire`] waits by default: a holder may make a
    /// refresh request, one retry and a keyring call, each with a 30 second
    /// deadline.
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

    /// Takes the lock for the credentials file at `credentials`, trying every
    /// 100 ms for up to `timeout`, blocking the thread. Running out of time
    /// is a [`Failure::Unavailable`] error naming the lock file.
    pub fn acquire(credentials: &Path, timeout: Duration) -> Result<Self> {
        let deadline = Instant::now().checked_add(timeout);
        let (file, path) = open(credentials)?;
        loop {
            if try_lock(&file, &path)? {
                return Ok(Self { _file: file });
            }
            if passed(deadline) {
                return Err(timed_out(&path));
            }
            std::thread::sleep(POLL);
        }
    }

    /// [`StoreLock::acquire`] for async code: waits with the runtime's timer
    /// instead of blocking the thread.
    pub async fn acquire_async(credentials: &Path, timeout: Duration) -> Result<Self> {
        let deadline = Instant::now().checked_add(timeout);
        let (file, path) = open(credentials)?;
        loop {
            if try_lock(&file, &path)? {
                return Ok(Self { _file: file });
            }
            if passed(deadline) {
                return Err(timed_out(&path));
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

/// Opens (creating, owner-only, with its directory) the lock file for the
/// credentials file at `credentials`. A lock file that is a symlink, not a
/// regular file, or owned by another user is refused.
fn open(credentials: &Path) -> Result<(File, PathBuf)> {
    let path = lock_path(credentials).map_err(|error| {
        Error::new(format!(
            "Could not find the credentials lock for {}: {error}",
            credentials.display()
        ))
        .with_source(error)
    })?;
    let file = open_lock_file(&path).map_err(|error| {
        Error::new(format!(
            "Could not open the credentials lock {}: {error}",
            path.display()
        ))
        .with_source(error)
    })?;
    Ok((file, path))
}

fn open_lock_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        private_file::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A symlink in place of the lock file fails to open instead of being
        // followed, and a FIFO does not block.
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(symlink_refused)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if metadata.uid() != private_file::current_user(directory)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "it belongs to another user",
            ));
        }
    }
    Ok(file)
}

/// Names the reason `O_NOFOLLOW` refused a symlink.
#[cfg(unix)]
fn symlink_refused(error: io::Error) -> io::Error {
    if error.raw_os_error() == Some(libc::ELOOP) {
        io::Error::other("it is a symlink")
    } else {
        error
    }
}

#[cfg(not(unix))]
fn symlink_refused(error: io::Error) -> io::Error {
    error
}

/// Whether the lock was taken; `false` while another holder has it.
fn try_lock(file: &File, path: &Path) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(Error::new(format!(
            "Could not lock the credentials lock {}: {error}",
            path.display()
        ))
        .with_source(error)),
    }
}

/// Whether `deadline` has passed; a deadline too far out to represent never
/// does.
fn passed(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|deadline| Instant::now() >= deadline)
}

fn timed_out(path: &Path) -> Error {
    Error::failed(
        Failure::Unavailable,
        format!(
            "Another linear process is holding the credentials lock ({})",
            path.display()
        ),
    )
    .with_hint("Wait for it to finish, then run the command again.")
}

#[cfg(test)]
mod tests;
