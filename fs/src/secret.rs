//! A file that holds a secret for a host — the MCP host's bearer token
//! (`spec/mcp.md` §1) — readable and writable by its owner alone. The file
//! is opened once, never through a symbolic link, and everything is checked
//! on that one descriptor, so nothing can change between the check and the
//! read: a regular file, this user's, with no group or other permission
//! bits and no access control list. A new one is made with an exclusive
//! create at mode 0600 inside a fresh folder of the owner's alone, whose
//! inherited ACL is gone before anything goes in, then written, checked
//! the same way, and published under its name by a rename that never
//! replaces: no name another user can reach ever points at it while it
//! could carry an ACL.

use super::{STAGING_PREFIX, sys};
use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

/// `N` bytes from the system's random source, `/dev/urandom`, read whole:
/// for a secret the core makes, such as a device's (decision 40).
pub fn random_bytes<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Why a file cannot hold a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// Nothing is there.
    Absent,
    /// A symbolic link, which is never followed.
    Link,
    /// A folder, a pipe, or a device: not a regular file.
    NotRegular,
    /// It belongs to another user.
    NotYours,
    /// Its mode lets its group or others read or write it.
    Shared,
    /// It has an access control list, which may let others in.
    Acl,
    /// It holds more than the reader takes.
    TooLarge,
    /// Something appeared at the name while it was being made.
    Exists,
    /// The system refused or failed.
    Io(io::ErrorKind),
}

fn failed(errno: Errno) -> SecretError {
    SecretError::Io(io::Error::from(errno).kind())
}

/// Refuses what is not a regular file of this user's that no one else may
/// read or write.
fn private(fd: BorrowedFd<'_>) -> Result<(), SecretError> {
    let stat = rustix::fs::fstat(fd).map_err(failed)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(SecretError::NotRegular);
    }
    if stat.st_uid != rustix::process::geteuid().as_raw() {
        return Err(SecretError::NotYours);
    }
    if Mode::from_raw_mode(stat.st_mode).intersects(Mode::RWXG | Mode::RWXO) {
        return Err(SecretError::Shared);
    }
    match sys::has_acl(fd) {
        Ok(false) => Ok(()),
        Ok(true) => Err(SecretError::Acl),
        Err(error) => Err(SecretError::Io(error.kind())),
    }
}

/// The secret in the file at `path`, at most `max` bytes, once the file
/// shows it is its owner's alone.
pub fn read_secret(path: &Path, max: u64) -> Result<Vec<u8>, SecretError> {
    // No link is followed, and a pipe opens without waiting for a writer.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = rustix::fs::open(path, flags, Mode::empty()).map_err(|errno| match errno {
        Errno::NOENT => SecretError::Absent,
        Errno::LOOP => SecretError::Link,
        other => failed(other),
    })?;
    private(fd.as_fd())?;
    let mut bytes = Vec::new();
    std::fs::File::from(fd)
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| SecretError::Io(error.kind()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
        return Err(SecretError::TooLarge);
    }
    Ok(bytes)
}

/// The folder that holds `path`: `.` for a bare name.
fn above(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// Refuses what is not a folder of this user's that no one else may open.
fn private_folder(fd: BorrowedFd<'_>) -> Result<(), SecretError> {
    let stat = rustix::fs::fstat(fd).map_err(failed)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        return Err(SecretError::NotRegular);
    }
    if stat.st_uid != rustix::process::geteuid().as_raw() {
        return Err(SecretError::NotYours);
    }
    if Mode::from_raw_mode(stat.st_mode).intersects(Mode::RWXG | Mode::RWXO) {
        return Err(SecretError::Shared);
    }
    match sys::has_acl(fd) {
        Ok(false) => Ok(()),
        Ok(true) => Err(SecretError::Acl),
        Err(error) => Err(SecretError::Io(error.kind())),
    }
}

/// The folder at `path`, opened. An absent one is made, and any absent
/// folder above it: each for its owner alone, mode 0700 without the ACL it
/// would inherit, and checked so before the next is made in it. A folder
/// that exists is left as it is.
fn folder(path: &Path) -> Result<OwnedFd, SecretError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    match rustix::fs::open(path, flags, Mode::empty()) {
        Ok(fd) => return Ok(fd),
        Err(Errno::NOENT) => {}
        Err(errno) => return Err(failed(errno)),
    }
    let name = path
        .file_name()
        .ok_or(SecretError::Io(io::ErrorKind::NotFound))?;
    let parent = folder(above(path))?;
    match private_new_folder(&parent, name) {
        // Made by another meanwhile: taken only as a private folder.
        Err(SecretError::Exists) => {
            let found = rustix::fs::openat(&parent, name, flags | OFlags::NOFOLLOW, Mode::empty())
                .map_err(failed)?;
            private_folder(found.as_fd())?;
            Ok(found)
        }
        made => made,
    }
}

/// A new folder `name` in `dir`, for its owner alone: made at 0700, rid of
/// the ACL it inherited, and checked so before anything goes in; removed
/// again when a step after its creation fails. A name taken is `Exists`.
fn private_new_folder(dir: &OwnedFd, name: &OsStr) -> Result<OwnedFd, SecretError> {
    rustix::fs::mkdirat(dir, name, Mode::RWXU).map_err(|errno| match errno {
        Errno::EXIST => SecretError::Exists,
        other => failed(other),
    })?;
    let made = (|| {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(dir, name, flags, Mode::empty()).map_err(failed)?;
        rustix::fs::fchmod(&fd, Mode::RWXU).map_err(failed)?;
        sys::strip_acl(fd.as_fd()).map_err(|error| SecretError::Io(error.kind()))?;
        private_folder(fd.as_fd())?;
        Ok(fd)
    })();
    if made.is_err() {
        let _ = rustix::fs::unlinkat(dir, name, AtFlags::REMOVEDIR);
    }
    made
}

/// Makes a file at `path` that holds `secret`, readable and writable by
/// its owner alone, and the folders above it that are absent, as
/// [`folder`] makes them. It never replaces anything: a name already taken
/// is `Exists`. A file that fails a step after its creation is removed.
pub fn write_secret(path: &Path, secret: &[u8]) -> Result<(), SecretError> {
    let name = path
        .file_name()
        .ok_or(SecretError::Io(io::ErrorKind::InvalidInput))?;
    let dir = folder(above(path))?;
    // Made where its folder hands an ACL to new files, the file would
    // carry it under its own name until it was stripped, and whoever
    // opened it meanwhile would keep that descriptor. So it is made in a
    // fresh folder of the owner's alone, whose own inherited ACL is gone
    // before anything goes in; it is written and checked there, and only
    // then published under its name, by a rename that never replaces.
    let staging = random_bytes::<8>().map_err(|e| SecretError::Io(e.kind()))?;
    let staging = format!("{STAGING_PREFIX}{:016x}", u64::from_le_bytes(staging));
    let stage = private_new_folder(&dir, OsStr::new(&staging))?;
    let published = (|| {
        let owner_only = Mode::RUSR | Mode::WUSR;
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&stage, name, flags, owner_only).map_err(failed)?;
        created();
        let written = (|| {
            rustix::fs::fchmod(&fd, owner_only).map_err(failed)?;
            private(fd.as_fd())?;
            let mut file = std::fs::File::from(fd);
            file.write_all(secret)
                .and_then(|()| file.sync_all())
                .map_err(|error| SecretError::Io(error.kind()))?;
            sys::rename_no_replace_into(stage.as_fd(), name, dir.as_fd(), name).map_err(|error| {
                if error.raw_os_error() == Some(Errno::EXIST.raw_os_error()) {
                    SecretError::Exists
                } else {
                    SecretError::Io(error.kind())
                }
            })
        })();
        if written.is_err() {
            let _ = rustix::fs::unlinkat(&stage, name, AtFlags::empty());
        }
        written
    })();
    let _ = rustix::fs::unlinkat(&dir, staging.as_str(), AtFlags::REMOVEDIR);
    published
}

#[cfg(test)]
thread_local! {
    /// Runs, in tests, the moment the new file has a name, so a test can
    /// look at what another user could open then.
    static CREATED: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn created() {
    CREATED.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook();
        }
    });
}

#[cfg(not(test))]
fn created() {}

#[cfg(test)]
mod tests;
