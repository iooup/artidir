//! The program's folder, and the files it keeps there: the bindings, the
//! keys' file where there is no keychain, the log, and their locks.
//!
//! The folder is opened once, never through a link, and checked on that
//! descriptor: a folder of the user's alone, mode `0700`. Every file in it
//! is opened relative to that descriptor, never through a link and without
//! waiting on a pipe, and checked on its own descriptor before a byte is
//! read: a plain file, the user's, with no group or other permission bits
//! and, on Linux, no access control list. A file is replaced whole: written
//! to a new name at mode `0600`, then renamed over the old one. A body no
//! pipe holds is written, for `curl`, to a file whose name is taken away
//! before a byte of it is written (`Folder::unnamed`).

use crate::problem::Problem;
use crate::secret::Secret;
use rustix::fs::{self, AtFlags, FileType, FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The program's folder, open.
pub struct Folder {
    dir: OwnedFd,
    pub path: PathBuf,
    uid: u32,
}

/// A lock held on one of the folder's lock files, released when dropped.
pub struct Lock {
    _fd: OwnedFd,
}

/// The access control lists Linux keeps in extended attributes.
#[cfg(target_os = "linux")]
const ACLS: [&str; 2] = ["system.posix_acl_access", "system.posix_acl_default"];

#[cfg(target_os = "linux")]
fn has_acl<Fd: AsFd>(fd: Fd) -> bool {
    ACLS.iter()
        .any(|name| fs::fgetxattr_query(&fd, *name).is_ok())
}

/// Elsewhere the access control lists are not read: on a Mac the keys are
/// in the Keychain, and a list is read only through calls this program
/// does not make (`README.md`, its folder).
#[cfg(not(target_os = "linux"))]
fn has_acl<Fd: AsFd>(_fd: Fd) -> bool {
    false
}

/// Takes away the lists a folder it just made inherited.
#[cfg(target_os = "linux")]
fn remove_acls<Fd: AsFd>(fd: Fd) {
    for name in ACLS {
        let _ = fs::fremovexattr(&fd, name);
    }
}

#[cfg(not(target_os = "linux"))]
fn remove_acls<Fd: AsFd>(_fd: Fd) {}

fn shown(path: &Path) -> String {
    crate::text::shown(&path.to_string_lossy(), 400)
}

/// How the name of a file [`Folder::unnamed`] makes begins.
const UNNAMED: &str = ".body.";

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

impl Folder {
    /// The folder at `path`, checked; `None` when there is none.
    pub fn open(path: &Path, uid: u32) -> Result<Option<Folder>, Problem> {
        let dir = match fs::open(path, DIR_FLAGS, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP | Errno::NOTDIR) => {
                return Err(Problem::refused(
                    "folder_invalid",
                    format!(
                        "{} is not a folder of its own: a link or a file has its name",
                        shown(path)
                    ),
                ));
            }
            Err(e) => {
                return Err(Problem::cannot(
                    "folder_unreadable",
                    format!("{} could not be opened: {e}", shown(path)),
                ));
            }
        };
        let stat = fs::fstat(&dir).map_err(|e| {
            Problem::cannot(
                "folder_unreadable",
                format!("{} could not be read: {e}", shown(path)),
            )
        })?;
        let mode = Mode::from_raw_mode(stat.st_mode).bits();
        if stat.st_uid != uid {
            return Err(Problem::refused(
                "folder_invalid",
                format!("{} belongs to another user", shown(path)),
            ));
        }
        if mode & 0o077 != 0 || has_acl(&dir) {
            return Err(Problem::refused(
                "folder_invalid",
                format!(
                    "{} may be reached by others than its owner: make it its owner's alone (chmod 700, and no access control list)",
                    shown(path)
                ),
            ));
        }
        Ok(Some(Folder {
            dir,
            path: path.to_path_buf(),
            uid,
        }))
    }

    /// The folder at `path`, made when there is none: at mode `0700`, with
    /// any access control list it inherited taken away, and the folders
    /// above it as the system makes them.
    pub fn make(path: &Path, uid: u32) -> Result<Folder, Problem> {
        let cannot = |e: std::io::Error| {
            Problem::cannot(
                "folder_unwritable",
                format!("{} could not be made: {e}", shown(path)),
            )
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(cannot)?;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {
                if let Ok(fd) = fs::open(path, DIR_FLAGS, Mode::empty()) {
                    remove_acls(&fd);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(cannot(e)),
        }
        Folder::open(path, uid)?
            .ok_or_else(|| Problem::cannot("folder_unwritable", format!("{} is gone", shown(path))))
    }

    fn file_path(&self, name: &str) -> String {
        shown(&self.path.join(name))
    }

    /// Opens `name` in the folder, never through a link and without waiting
    /// on a pipe, and checks it on its descriptor. `None` when it is not
    /// there and `flags` does not make it.
    fn open_checked(&self, name: &str, flags: OFlags) -> Result<Option<OwnedFd>, Problem> {
        let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let fd = match fs::openat(&self.dir, name, flags, Mode::from_raw_mode(0o600)) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP) => {
                return Err(Problem::refused(
                    "file_invalid",
                    format!(
                        "{} is a link: artidir-keys reads and writes no file of its own through a link",
                        self.file_path(name)
                    ),
                ));
            }
            Err(e) => {
                return Err(Problem::cannot(
                    "file_unreadable",
                    format!("{} could not be opened: {e}", self.file_path(name)),
                ));
            }
        };
        let stat = fs::fstat(&fd).map_err(|e| {
            Problem::cannot(
                "file_unreadable",
                format!("{} could not be read: {e}", self.file_path(name)),
            )
        })?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(Problem::refused(
                "file_invalid",
                format!("{} is not a plain file", self.file_path(name)),
            ));
        }
        if stat.st_uid != self.uid {
            return Err(Problem::refused(
                "file_invalid",
                format!("{} belongs to another user", self.file_path(name)),
            ));
        }
        if Mode::from_raw_mode(stat.st_mode).bits() & 0o077 != 0 || has_acl(&fd) {
            return Err(Problem::refused(
                "file_invalid",
                format!(
                    "{} may be read or written by others than its owner: make it its owner's alone (chmod 600, and no access control list)",
                    self.file_path(name)
                ),
            ));
        }
        Ok(Some(fd))
    }

    /// The bytes of `name`, at most `max` of them; `None` when it is not
    /// there. More than `max` is refused.
    pub fn read(&self, name: &str, max: u64) -> Result<Option<Secret>, Problem> {
        let Some(fd) = self.open_checked(name, OFlags::RDONLY)? else {
            return Ok(None);
        };
        let size = fs::fstat(&fd).map(|s| s.st_size).unwrap_or(0);
        let room = usize::try_from(u64::try_from(size).unwrap_or(0).min(max) + 1).unwrap_or(0);
        let mut file = std::fs::File::from(fd).take(max + 1);
        let mut bytes = Secret::with_capacity(room);
        let mut chunk = [0u8; 8192];
        loop {
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => bytes.extend(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    chunk.fill(0);
                    return Err(Problem::cannot(
                        "file_unreadable",
                        format!("{} could not be read: {e}", self.file_path(name)),
                    ));
                }
            }
        }
        chunk.fill(0);
        std::hint::black_box(&chunk);
        if bytes.len() as u64 > max {
            return Err(Problem::refused(
                "file_invalid",
                format!("{} is larger than {max} bytes", self.file_path(name)),
            ));
        }
        Ok(Some(bytes))
    }

    /// The last `max` bytes of `name` at most, from the first whole line
    /// in them; `None` when it is not there. For the log, which is never
    /// secret and is read from its end however long it has grown.
    pub fn read_tail(&self, name: &str, max: u64) -> Result<Option<Vec<u8>>, Problem> {
        let Some(fd) = self.open_checked(name, OFlags::RDONLY)? else {
            return Ok(None);
        };
        let size = fs::fstat(&fd)
            .map(|s| u64::try_from(s.st_size).unwrap_or(0))
            .unwrap_or(0);
        let start = size.saturating_sub(max);
        let unreadable = |e: &dyn std::fmt::Display| {
            Problem::cannot(
                "file_unreadable",
                format!("{} could not be read: {e}", self.file_path(name)),
            )
        };
        let mut file = std::fs::File::from(fd);
        file.seek(SeekFrom::Start(start))
            .map_err(|e| unreadable(&e))?;
        let mut bytes = Vec::new();
        file.take(max)
            .read_to_end(&mut bytes)
            .map_err(|e| unreadable(&e))?;
        if start > 0 {
            let first = bytes
                .iter()
                .position(|b| *b == b'\n')
                .map_or(bytes.len(), |n| n + 1);
            bytes.drain(..first);
        }
        Ok(Some(bytes))
    }

    /// Replaces `name` whole with `bytes`: written to a new name of its own
    /// at mode `0600`, made to disk, then renamed over the old.
    pub fn replace(&self, name: &str, bytes: &[u8]) -> Result<(), Problem> {
        self.sweep(name);
        let temp = format!(".{name}.{}", random_hex(8));
        let cannot = |e: &dyn std::fmt::Display| {
            Problem::cannot(
                "file_unwritable",
                format!("{} could not be written: {e}", self.file_path(name)),
            )
        };
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = fs::openat(&self.dir, temp.as_str(), flags, Mode::from_raw_mode(0o600))
            .map_err(|e| cannot(&e))?;
        let written = (|| -> std::io::Result<()> {
            fs::fchmod(&fd, Mode::from_raw_mode(0o600))?;
            let mut file = std::fs::File::from(fd);
            file.write_all(bytes)?;
            file.sync_all()?;
            Ok(())
        })();
        let renamed = written.and_then(|()| {
            fs::renameat(&self.dir, temp.as_str(), &self.dir, name).map_err(std::io::Error::from)
        });
        if let Err(e) = renamed {
            let _ = fs::unlinkat(&self.dir, temp.as_str(), AtFlags::empty());
            return Err(cannot(&e));
        }
        let _ = fs::fsync(&self.dir);
        Ok(())
    }

    /// Adds the line `line` at the end of `name`, made at mode `0600` when
    /// it is not there, in one write. When `name` does not end in a
    /// newline, as after a write that stopped part way, one comes first,
    /// so the part is a line of its own and the new line stays whole.
    /// Gives its size after. The caller holds a lock over `name`.
    pub fn append_line(&self, name: &str, line: &[u8]) -> Result<u64, Problem> {
        let flags = OFlags::RDWR | OFlags::APPEND | OFlags::CREATE;
        let fd = self.open_checked(name, flags)?.ok_or_else(|| {
            Problem::cannot(
                "file_unwritable",
                format!("{} could not be made", self.file_path(name)),
            )
        })?;
        let mut file = std::fs::File::from(fd);
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut last = *b"\n";
        if size > 0 {
            use std::os::unix::fs::FileExt;
            file.read_exact_at(&mut last, size - 1).map_err(|e| {
                Problem::cannot(
                    "file_unreadable",
                    format!("{} could not be read: {e}", self.file_path(name)),
                )
            })?;
        }
        let mut bytes = Vec::with_capacity(line.len() + 1);
        if last[0] != b'\n' {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(line);
        file.write_all(&bytes).map_err(|e| {
            Problem::cannot(
                "file_unwritable",
                format!("{} could not be written: {e}", self.file_path(name)),
            )
        })?;
        Ok(file.metadata().map(|m| m.len()).unwrap_or(0))
    }

    /// Holds the lock file `name` until the lock is dropped, waiting for
    /// whoever holds it.
    pub fn lock(&self, name: &str) -> Result<Lock, Problem> {
        let fd = self.lock_file(name)?;
        fs::flock(&fd, FlockOperation::LockExclusive).map_err(|e| {
            Problem::cannot(
                "file_unwritable",
                format!("{} could not be locked: {e}", self.file_path(name)),
            )
        })?;
        Ok(Lock { _fd: fd })
    }

    /// Holds the lock file `name` until the lock is dropped, waiting at
    /// most `within` for whoever holds it.
    pub fn lock_within(&self, name: &str, within: Duration) -> Result<Lock, Problem> {
        let fd = self.lock_file(name)?;
        let until = Instant::now() + within;
        loop {
            match fs::flock(&fd, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => return Ok(Lock { _fd: fd }),
                Err(Errno::WOULDBLOCK | Errno::INTR) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(Errno::WOULDBLOCK) => {
                    return Err(Problem::cannot(
                        "file_busy",
                        format!(
                            "{} was held by another use for more than {} seconds",
                            self.file_path(name),
                            within.as_secs()
                        ),
                    ));
                }
                Err(e) => {
                    return Err(Problem::cannot(
                        "file_unwritable",
                        format!("{} could not be locked: {e}", self.file_path(name)),
                    ));
                }
            }
        }
    }

    fn lock_file(&self, name: &str) -> Result<OwnedFd, Problem> {
        self.open_checked(name, OFlags::RDWR | OFlags::CREATE)?
            .ok_or_else(|| {
                Problem::cannot(
                    "file_unwritable",
                    format!("{} could not be made", self.file_path(name)),
                )
            })
    }

    /// A file of the folder's with no name, for a body `curl` reads: made
    /// at mode `0600` under a name of its own, `.body.` and 16 hex digits,
    /// opened again to be read, without waiting, and its name taken away
    /// before a byte is written to it. It is refused when what was opened
    /// again is not the file made, or when the file still has a name, as on
    /// a file system that keeps a removed file under one while it is open.
    /// Gives the descriptor it is written through and the one it is read
    /// through; its room goes back to the system once both are closed. A
    /// name a program stopped in between left holds nothing, and
    /// [`Folder::sweep_unnamed`] takes it away.
    pub fn unnamed(&self) -> Result<(std::fs::File, OwnedFd), Problem> {
        let name = format!("{UNNAMED}{}", random_hex(8));
        let cannot = |e: &dyn std::fmt::Display| {
            Problem::cannot(
                "file_unwritable",
                format!(
                    "a file for the body could not be made in {}: {e}; nothing was sent",
                    shown(&self.path)
                ),
            )
        };
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let writer = fs::openat(&self.dir, name.as_str(), flags, Mode::from_raw_mode(0o600))
            .map_err(|e| cannot(&e))?;
        #[cfg(test)]
        if let Some(between) = crate::tests::BETWEEN.with(std::cell::Cell::get) {
            between(&self.path.join(&name));
        }
        let reader = fs::openat(
            &self.dir,
            name.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        );
        let unnamed = fs::unlinkat(&self.dir, name.as_str(), AtFlags::empty());
        let reader = reader.map_err(|e| cannot(&e))?;
        unnamed.map_err(|e| cannot(&e))?;
        let (w, r) = match (fs::fstat(&writer), fs::fstat(&reader)) {
            (Ok(w), Ok(r)) => (w, r),
            (Err(e), _) | (_, Err(e)) => return Err(cannot(&e)),
        };
        if w.st_dev != r.st_dev || w.st_ino != r.st_ino {
            return Err(cannot(&"what was opened again is not the file made"));
        }
        if w.st_nlink != 0 {
            return Err(cannot(
                &"the file still has a name once it was taken away, as on a network file system: send a body a pipe holds, or keep the folder on a disk of the machine",
            ));
        }
        // Read by `curl` as a plain file, which waits on nothing.
        fs::fcntl_setfl(&reader, OFlags::empty()).map_err(|e| cannot(&e))?;
        Ok((std::fs::File::from(writer), reader))
    }

    /// Takes away the names [`Folder::unnamed`] left when a program was
    /// stopped between making a file and taking its name away: each holds
    /// nothing, and is a minute old, so no call still making one has it.
    /// Each `send` calls it.
    pub fn sweep_unnamed(&self) {
        let Ok(mut dir) = fs::Dir::read_from(&self.dir) else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut left = Vec::new();
        while let Some(Ok(entry)) = dir.next() {
            let bytes = entry.file_name().to_bytes();
            if let Some(rest) = bytes.strip_prefix(UNNAMED.as_bytes())
                && rest.len() == 16
                && rest
                    .iter()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            {
                left.push(entry.file_name().to_owned());
            }
        }
        for name in left {
            let Ok(stat) = fs::statat(&self.dir, name.as_c_str(), AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            let old = u64::try_from(stat.st_mtime).is_ok_and(|t| t.saturating_add(60) < now);
            if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat.st_size == 0
                && old
            {
                let _ = fs::unlinkat(&self.dir, name.as_c_str(), AtFlags::empty());
            }
        }
    }

    /// Removes the copies of `name` a replace the system stopped left
    /// beside it: `.<name>.` and 16 hex digits. Each replace of a file
    /// runs under that file's lock, so no other is writing one.
    fn sweep(&self, name: &str) {
        let prefix = format!(".{name}.");
        let Ok(mut dir) = fs::Dir::read_from(&self.dir) else {
            return;
        };
        let mut left = Vec::new();
        while let Some(Ok(entry)) = dir.next() {
            let bytes = entry.file_name().to_bytes();
            if let Some(rest) = bytes.strip_prefix(prefix.as_bytes())
                && rest.len() == 16
                && rest
                    .iter()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            {
                left.push(bytes.to_vec());
            }
        }
        for name in left {
            if let Ok(name) = std::ffi::CString::new(name) {
                let _ = fs::unlinkat(&self.dir, name.as_c_str(), AtFlags::empty());
            }
        }
    }
}

/// `n` random bytes as hex, from the system's source of randomness.
pub fn random_hex(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    if read.is_err() {
        // A name that still differs between two calls of one process.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seed = now ^ u128::from(std::process::id());
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (seed >> ((i % 16) * 8)) as u8;
        }
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
