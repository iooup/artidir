//! A folder held by its descriptor, outside every source: what a companion
//! opens, its agent's folder and the copy it keeps of it (`ARCHITECTURE.md` §3).
//! Where a [`Root`](crate::Root) names what it holds by a Ref and leaves
//! hidden names out, a `Folder` names each entry by its bytes, hidden ones
//! among them, and leaves the meaning of a name to its caller.
//!
//! Each name is one entry of the folder, never a path, and is never
//! followed when it is a link: a folder below is opened from the one above
//! it, and a file is opened only when it is a regular file. What is held
//! is the folder that was opened, so a link put in its place, or in the
//! place of a folder above it, after it was opened leads nothing that goes
//! through it.

use crate::sys;
use cap_std::fs::{Dir, Metadata, MetadataExt};
use rustix::fs::{AtFlags, Mode, OFlags};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt as StdMetadataExt;
use std::path::{Path, PathBuf};

/// What a name in a folder is, as the name itself, never what a link at it
/// leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    Link,
    /// A FIFO, a socket, or a device.
    Other,
}

/// What a name in a folder is, its permission bits, its size when it is a
/// file, and its (device, inode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub kind: Kind,
    pub mode: u32,
    pub size: u64,
    pub identity: (u64, u64),
}

impl Stat {
    fn of(meta: &Metadata) -> Stat {
        let file_type = meta.file_type();
        let kind = if file_type.is_symlink() {
            Kind::Link
        } else if file_type.is_dir() {
            Kind::Folder
        } else if file_type.is_file() {
            Kind::File
        } else {
            Kind::Other
        };
        Stat {
            kind,
            mode: meta.mode() & 0o7777,
            size: if kind == Kind::File { meta.len() } else { 0 },
            identity: (meta.dev(), meta.ino()),
        }
    }

    /// What an open file is.
    fn of_open(meta: &std::fs::Metadata) -> Stat {
        let kind = if meta.file_type().is_file() {
            Kind::File
        } else if meta.file_type().is_dir() {
            Kind::Folder
        } else {
            Kind::Other
        };
        Stat {
            kind,
            mode: StdMetadataExt::mode(meta) & 0o7777,
            size: if kind == Kind::File { meta.len() } else { 0 },
            identity: (StdMetadataExt::dev(meta), StdMetadataExt::ino(meta)),
        }
    }
}

/// The permission bits of `bits`, as the system takes them.
fn mode(bits: u32) -> Mode {
    [
        (0o400, Mode::RUSR),
        (0o200, Mode::WUSR),
        (0o100, Mode::XUSR),
        (0o040, Mode::RGRP),
        (0o020, Mode::WGRP),
        (0o010, Mode::XGRP),
        (0o004, Mode::ROTH),
        (0o002, Mode::WOTH),
        (0o001, Mode::XOTH),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .fold(Mode::empty(), |all, (_, flag)| all | flag)
}

/// A folder held open.
#[derive(Debug)]
pub struct Folder {
    dir: Dir,
}

/// Refuses what is not one entry name: empty, `.`, `..`, or holding `/` or
/// NUL.
fn entry(name: &OsStr) -> io::Result<&OsStr> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not one name in a folder",
        ));
    }
    // A NUL is refused by the system's call, which takes a C string.
    Ok(name)
}

fn opened(fd: OwnedFd) -> Folder {
    Folder { dir: Dir::from(fd) }
}

impl Folder {
    /// Opens the folder at `path`, a native path its caller was given:
    /// each name on the way is resolved as the system resolves it, links
    /// among them, and what is held is the folder it reached.
    /// [`Folder::real_path`] says where that is.
    pub fn open(path: &Path) -> io::Result<Folder> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        Ok(opened(rustix::fs::open(path, flags, Mode::empty())?))
    }

    /// The path the system keeps for the folder held: where it is now,
    /// with no link on it.
    pub fn real_path(&self) -> io::Result<PathBuf> {
        let bytes = sys::fd_path(self.dir.as_fd())?;
        Ok(PathBuf::from(OsString::from_vec(bytes)))
    }

    /// Its own (device, inode).
    pub fn identity(&self) -> io::Result<(u64, u64)> {
        let meta = self.dir.dir_metadata()?;
        Ok((meta.dev(), meta.ino()))
    }

    /// Every name in it, hidden ones among them, in the order of their
    /// bytes.
    pub fn names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for item in self.dir.entries()? {
            names.push(item?.file_name());
        }
        names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        Ok(names)
    }

    /// What `name` is in it, a link as a link.
    pub fn stat(&self, name: &OsStr) -> io::Result<Stat> {
        Ok(Stat::of(&self.dir.symlink_metadata(entry(name)?)?))
    }

    /// Opens the folder `name` in it, never through a link.
    pub fn folder(&self, name: &OsStr) -> io::Result<Folder> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&self.dir, entry(name)?, flags, Mode::empty())?;
        Ok(opened(fd))
    }

    /// Opens the file `name` in it for reading, only when it is a regular
    /// file: never through a link, and with nothing waiting for a writer
    /// when a FIFO was put there. `seen`, what a caller found at the name
    /// before, must be what is open, or nothing is.
    pub fn open_file(&self, name: &OsStr, seen: Option<&Stat>) -> io::Result<(File, Stat)> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = File::from(rustix::fs::openat(
            &self.dir,
            entry(name)?,
            flags,
            Mode::empty(),
        )?);
        let stat = Stat::of_open(&file.metadata()?);
        match seen {
            Some(seen) if stat.kind != Kind::File || seen.identity != stat.identity => {
                Err(io::Error::other("it changed while it was read"))
            }
            None if stat.kind != Kind::File => Err(io::Error::other("it is not a plain file")),
            _ => Ok((file, stat)),
        }
    }

    /// The bytes of the regular file `name` in it, at most `max` of them,
    /// opened as [`Folder::open_file`] opens one.
    pub fn read(&self, name: &OsStr, max: u64) -> io::Result<Vec<u8>> {
        let (file, _) = self.open_file(name, None)?;
        let mut bytes = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            return Err(io::Error::other(format!("it is larger than {max} bytes")));
        }
        Ok(bytes)
    }

    /// What the link `name` in it holds, never followed.
    pub fn read_link(&self, name: &OsStr) -> io::Result<OsString> {
        let target = rustix::fs::readlinkat(&self.dir, entry(name)?, Vec::new())?;
        Ok(OsString::from_vec(target.into_bytes()))
    }

    /// Makes the new file `name` in it, with the permission bits `bits`
    /// less the process's umask, open for writing: never
    /// over anything there, a link among them.
    pub fn create_new(&self, name: &OsStr, bits: u32) -> io::Result<File> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(&self.dir, entry(name)?, flags, mode(bits))?;
        Ok(File::from(fd))
    }

    /// Makes the new folder `name` in it, with the permission bits `bits`
    /// less the process's umask.
    pub fn create_folder(&self, name: &OsStr, bits: u32) -> io::Result<()> {
        Ok(rustix::fs::mkdirat(&self.dir, entry(name)?, mode(bits))?)
    }

    /// Makes the new link `name` in it, holding `target`.
    pub fn symlink(&self, target: &Path, name: &OsStr) -> io::Result<()> {
        Ok(rustix::fs::symlinkat(target, &self.dir, entry(name)?)?)
    }

    /// Renames `from` to `to`, both in it, replacing what `to` names.
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        Ok(rustix::fs::renameat(
            &self.dir,
            entry(from)?,
            &self.dir,
            entry(to)?,
        )?)
    }

    /// Removes the file or link `name` from it.
    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        Ok(rustix::fs::unlinkat(
            &self.dir,
            entry(name)?,
            AtFlags::empty(),
        )?)
    }

    /// Flushes its entries, so a name made in it outlasts a crash.
    pub fn sync(&self) -> io::Result<()> {
        sys::sync_ordered(self.dir.as_fd())
    }
}

#[cfg(test)]
mod tests;
