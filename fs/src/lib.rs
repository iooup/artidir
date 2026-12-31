//! `artidir-fs`: secure roots over `cap-std` (`spec/refs-and-storage.md` §3,
//! decision 15, decision 56). With the core's watcher, the only code of the
//! workspace's core and companion that touches the filesystem; it decides
//! no authority: who may reach what is the core's policy, and a
//! companion's own decision.
//!
//! Each source root is a `cap_std::fs::Dir`, which resolves paths component
//! by component and never leaves the root: a symlink is followed only when
//! its target stays inside, and an absolute symlink never is. For every
//! object it opens, this crate reports the **resolved Ref** — the Ref of the
//! object actually held open — from the path the system keeps for the open
//! descriptor, checked against the descriptor's device and inode. A resolved
//! path that is outside the root, hidden, or not a valid Ref is `Forbidden`.
//! Native paths never leave it, but to the core's watcher and its
//! settings.

mod download;
pub mod folder;
pub mod secret;
mod sys;
#[cfg(test)]
mod testing;
mod walk;

#[cfg(any(test, feature = "testing"))]
pub use download::away;
pub use walk::{Bounds, Reached, Unlisted, Walk};

/// The kqueue the core's watcher uses on iOS, which has no FSEvents; on
/// macOS for the tests of the core and of this crate.
#[cfg(any(
    target_os = "ios",
    all(target_os = "macos", any(test, feature = "testing"))
))]
pub use sys::{Fired, Kqueue, open_for_events};

use artidir_base::limits::DOWNLOAD_WAIT_SECS;
use artidir_base::refs::{Ref, Rel, SourceId};
use cap_std::fs::{Dir, File, FileType, Metadata, MetadataExt, OpenOptions, OpenOptionsExt};
use cap_std::fs::{Permissions, PermissionsExt};
use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Why work stopped before it finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    DeadlineExceeded,
}

/// What every call here that does I/O asks first, and between its steps:
/// whether the work may go on. The core's request context answers it with
/// its deadline and cancellation (`ARCHITECTURE.md` §4).
pub trait Check {
    fn check(&self) -> Result<(), Stop>;
}

/// Work that goes on to its end: for a program with no request to answer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unbounded;

impl Check for Unbounded {
    fn check(&self) -> Result<(), Stop> {
        Ok(())
    }
}

/// Stops discovering downloads on this thread: listing and opening a file
/// whose content is not on this machine must not fetch it. [`Root::open`]
/// does it for the thread that opens a root; a thread of the core's
/// watcher does it for itself. A thread that opens a root refuses
/// downloads for good: call the core from threads it owns, as the
/// channel's workers, never from a host's pooled threads.
pub fn refuse_downloads() {
    sys::refuse_downloads();
}

/// Why a filesystem operation failed. Carries no path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsError {
    /// The source root cannot be opened (`unavailable`).
    Unavailable,
    /// Nothing exists at the rel, or a symlink dangles (`not_found`).
    NotFound,
    /// A symlink leaves the root or loops, or what was opened cannot be
    /// named by a Ref (`forbidden`).
    Forbidden,
    /// A file was expected and a folder found.
    IsFolder,
    /// A folder was expected and something else found.
    NotAFolder,
    /// A FIFO, socket, or device: only regular files are read
    /// (`unsupported`).
    NotRegular,
    /// The file's content is not present locally (`unavailable`, detail
    /// `not_downloaded`).
    NotDownloaded,
    /// A no-replace rename found its target (`exists`).
    Exists,
    /// The volume, or the user's quota on it, is full (`unavailable`,
    /// detail `storage_full`).
    StorageFull,
    /// The system refuses the access: a read-only volume, the file's
    /// permissions, or macOS's privacy settings (`unavailable`, detail
    /// `denied`).
    Denied,
    /// The filesystem cannot rename without replacing (`unsupported`).
    Unsupported,
    /// A name for `rename_no_replace` is not a single entry name.
    InvalidName,
    /// The request's context stopped the work.
    Stopped(Stop),
    /// Any other I/O failure (`internal`).
    Io(io::ErrorKind),
}

impl From<Stop> for FsError {
    fn from(stop: Stop) -> FsError {
        FsError::Stopped(stop)
    }
}

/// What a non-blocking `flock` answered: taken, held by another, or an
/// error. ENOTSUP and EOPNOTSUPP are one value on Linux, which std reads as
/// `Unsupported`, and two on macOS, where std reads ENOTSUP, a volume's
/// answer when it keeps no locks, as `Uncategorized`: both are
/// `Io(Unsupported)` here, so a caller tells a volume without locks from a
/// lock that failed alike on both.
fn lock_answer(answer: rustix::io::Result<()>) -> Result<bool, FsError> {
    match answer {
        Ok(()) => Ok(true),
        Err(Errno::WOULDBLOCK) => Ok(false),
        Err(errno) if [Errno::NOTSUP, Errno::OPNOTSUPP].contains(&errno) => {
            Err(FsError::Io(io::ErrorKind::Unsupported))
        }
        Err(errno) => Err(io::Error::from(errno).into()),
    }
}

impl From<io::Error> for FsError {
    fn from(error: io::Error) -> FsError {
        // cap-std reports an escape as PermissionDenied with no OS error.
        if error.kind() == io::ErrorKind::PermissionDenied && error.raw_os_error().is_none() {
            return FsError::Forbidden;
        }
        match Errno::from_io_error(&error) {
            Some(Errno::NOENT | Errno::NOTDIR) => FsError::NotFound,
            Some(Errno::LOOP) => FsError::Forbidden,
            Some(Errno::EXIST) => FsError::Exists,
            Some(Errno::NOSPC | Errno::DQUOT) => FsError::StorageFull,
            Some(Errno::ROFS | Errno::ACCESS | Errno::PERM) => FsError::Denied,
            Some(errno) if sys::is_not_downloaded(errno) => FsError::NotDownloaded,
            _ => FsError::Io(error.kind()),
        }
    }
}

/// What `Root::above` found: the folders above a root, nearest first, and
/// whether the walk reached the top of the system's tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Above {
    pub folders: Vec<(u64, u64)>,
    pub whole: bool,
}

/// The (device, inode) a `stat` gives, as `MetadataExt` reads them.
fn stat_identity(stat: &rustix::fs::Stat) -> (u64, u64) {
    // `dev_t` is signed on macOS: read as `MetadataExt::dev` reads it.
    #[allow(clippy::unnecessary_cast)]
    (stat.st_dev as u64, stat.st_ino)
}

/// What `stat` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

/// An opened object's metadata and resolved Ref.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub kind: Kind,
    /// Bytes for a file; 0 for a folder.
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// False for a file whose content is not present locally.
    pub downloaded: bool,
    /// The permission bits (`0o7777`).
    pub mode: u32,
    /// Its (device, inode): another file at the same Ref has another.
    pub identity: (u64, u64),
    /// Its change time, seconds and nanoseconds: set by the system at each
    /// change to the file or its attributes, its times included, and set
    /// by no one else.
    pub changed: (i64, i64),
    pub resolved: Ref,
}

/// A regular file open for reading, present locally.
#[derive(Debug)]
pub struct OpenFile {
    pub file: File,
    pub meta: Meta,
}

/// An open folder and its resolved Ref.
#[derive(Debug)]
pub struct OpenDir {
    dir: Dir,
    resolved: Ref,
    identity: (u64, u64),
    born: Option<Born>,
}

/// When a file or folder came to be, as the system keeps it: whole
/// seconds since 1970 and the nanoseconds past them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Born {
    pub secs: i64,
    pub nanos: u32,
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// Set by a test that stands for a system that gives no birth time.
    static UNBORN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` as on a system that gives no birth time for any folder.
#[cfg(any(test, feature = "testing"))]
pub fn without_birth_times<T>(f: impl FnOnce() -> T) -> T {
    UNBORN.with(|u| u.set(true));
    let out = f();
    UNBORN.with(|u| u.set(false));
    out
}

/// The birth time in `meta`, read with the rest of it: none where the
/// system gives none, or gives one at or before 1970, as a volume that
/// keeps none reports it.
fn born(meta: &Metadata) -> Option<Born> {
    #[cfg(any(test, feature = "testing"))]
    if UNBORN.with(std::cell::Cell::get) {
        return None;
    }
    let since = meta
        .created()
        .ok()?
        .into_std()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let secs = i64::try_from(since.as_secs()).ok()?;
    (secs > 0).then_some(Born {
        secs,
        nanos: since.subsec_nanos(),
    })
}

/// How far a flush goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// The data is ordered before later writes: `F_BARRIERFSYNC` on macOS,
    /// `fsync` on Linux (`spec/refs-and-storage.md` §5.1 step 5).
    Ordered,
    /// The data is on stable storage: `F_FULLFSYNC` on macOS, `fsync` on
    /// Linux (§5.1 step 6).
    Full,
}

/// What a listed entry is, following in-root symlinks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
    /// A FIFO, socket, or device.
    Other,
    /// A symlink that leaves the root or loops.
    Forbidden,
}

/// One entry of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub kind: EntryKind,
    /// Whether the entry itself is a symlink. Its size and date are those of
    /// what it reaches, which may be elsewhere in the root: open it to learn
    /// the resolved Ref before showing them to a narrower principal.
    pub symlink: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// A folder's entries, sorted by name bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// The folder actually listed, after in-root symlinks.
    pub resolved: Ref,
    pub entries: Vec<Listed>,
    /// Entries left out because they cannot be named by a Ref (not UTF-8,
    /// or breaking `spec/format.md` §5) or examined (a dangling symlink).
    /// Hidden entries are left out without being counted.
    pub skipped: usize,
    /// Whether the listing stopped at its bound.
    pub truncated: bool,
}

/// The prefix of the names the core writes under before a rename publishes
/// them: temporary files and staged folders (`core/store`).
pub const STAGING_PREFIX: &str = ".artidir-tmp-";

/// A temporary file or staged folder of the core's (`STAGING_PREFIX`) that
/// a write left behind, as `Root::leftovers` found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// The folder that holds it, below the root, `.` for the root itself.
    /// It may pass through a hidden folder (`.artidir`), so it is text, not a
    /// `Rel`.
    pub folder: String,
    pub name: String,
    pub kind: Kind,
    /// A file's size, or the sum of the files' sizes in a staged folder.
    pub bytes: u64,
    pub modified: Option<SystemTime>,
}

/// What a search for leftovers found, sorted by folder and name bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leftovers {
    pub found: Vec<Leftover>,
    /// Whether the search stopped at its depth or entry bound.
    pub truncated: bool,
    /// The folders the search went through that hold an entry named as
    /// one of the names it was asked to mark, ignoring ASCII case, of any
    /// kind, links included: each as `Leftover::folder` gives it, sorted
    /// by its bytes.
    pub marked: Vec<String>,
}

/// A mounted source root.
#[derive(Debug)]
pub struct Root {
    source: SourceId,
    dir: Dir,
    /// The folder's (device, inode), read when it opened: the folder stays
    /// open for this value's life, so they never change.
    identity: (u64, u64),
}

/// How many times an object that another writer replaced between its open
/// and its check is opened again before the core gives up.
const REOPEN_ATTEMPTS: usize = 8;

/// How many folders above a root `Root::above` reads at most, and how many
/// names `Root::identity_at` follows: 256, whose `../..` path of 767 bytes
/// fits in the shortest path a system takes, 1024 bytes on macOS (which
/// holds about 341 `../`).
pub const ABOVE_MAX: usize = 256;

fn path_of(rel: &Rel) -> &Path {
    Path::new(rel.as_str())
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static LOOKED_UP: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many entries of its listings this thread looked up from the source
/// root.
#[cfg(any(test, feature = "testing"))]
pub fn looked_up() -> u64 {
    LOOKED_UP.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static OPENED_FROM_ROOT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many files this thread opened by their rel from a source root.
#[cfg(any(test, feature = "testing"))]
pub fn opened_from_root() -> u64 {
    OPENED_FROM_ROOT.with(std::cell::Cell::get)
}

impl Root {
    /// Opens the root of `source` at a native path, which stays in this
    /// value and is never reported. A thread that opens a root refuses
    /// downloads for good: call the core from threads it owns, as the
    /// channel's workers, never from a host's pooled threads.
    pub fn open(ctx: &dyn Check, source: SourceId, path: &Path) -> Result<Root, FsError> {
        ctx.check()?;
        sys::refuse_downloads();
        let dir = Dir::open_ambient_dir(path, cap_std::ambient_authority())
            .map_err(|_| FsError::Unavailable)?;
        Root::of(source, dir).map_err(|_| FsError::Unavailable)
    }

    /// The root of `source` at the open folder `dir`.
    fn of(source: SourceId, dir: Dir) -> Result<Root, FsError> {
        let meta = dir.dir_metadata()?;
        Ok(Root {
            source,
            dir,
            identity: (meta.dev(), meta.ino()),
        })
    }

    pub fn source(&self) -> &SourceId {
        &self.source
    }

    /// The same root, held by a descriptor of its own: for the core's
    /// watcher, whose thread outlives the call that opened it.
    pub fn try_clone(&self) -> Result<Root, FsError> {
        Ok(Root {
            source: self.source.clone(),
            dir: self.dir.try_clone()?,
            identity: self.identity,
        })
    }

    /// The folder's (device, inode), as it was opened: the same for every
    /// path that reaches it, and read with no call to the system.
    pub fn identity(&self) -> (u64, u64) {
        self.identity
    }

    /// The (device, inode) of each folder above this root, nearest first,
    /// to the top of the system's tree: each reached by `..` from the open
    /// folder, so they hold whatever path named the root and wherever it
    /// was moved since it opened. A step needs only that the folder be
    /// searched, never read. The list ends early, not `whole`, at a folder
    /// that cannot be searched now, after `ABOVE_MAX` folders, or when the
    /// request stopped. On macOS `..` of a folder the system also names on
    /// its data volume (a firmlink, as `/Users`) leads to the top of the
    /// system volume, never through the data volume's own folder.
    pub fn above(&self, ctx: &dyn Check) -> Above {
        let mut folders = Vec::new();
        let mut path = String::from("..");
        let mut below = self.identity;
        while folders.len() < ABOVE_MAX && ctx.check().is_ok() {
            let Ok(stat) = rustix::fs::statat(&self.dir, path.as_str(), AtFlags::empty()) else {
                break;
            };
            let folder = stat_identity(&stat);
            // The top of the tree is its own `..`.
            if folder == below {
                return Above {
                    folders,
                    whole: true,
                };
            }
            folders.push(folder);
            below = folder;
            path.push_str("/..");
        }
        Above {
            folders,
            whole: false,
        }
    }

    /// The (device, inode) of the folder at `names` below this root, each
    /// the name of a folder, never `.` or `..`: each step is a folder
    /// reached by its name, never through a link, and needs only that the
    /// folder it is in be searched. None where a name is missing, is not a
    /// folder, or is a link, or where `names` are more than `ABOVE_MAX`; an
    /// error where a step cannot be told now (the system refused it, or
    /// the request stopped). Each step is read by its whole path from this
    /// root, whose earlier names were each found a folder and no link.
    pub fn identity_at(
        &self,
        ctx: &dyn Check,
        names: &[&std::ffi::OsStr],
    ) -> Result<Option<(u64, u64)>, FsError> {
        if names.len() > ABOVE_MAX {
            return Ok(None);
        }
        let mut path = std::path::PathBuf::new();
        let mut found = None;
        for name in names {
            ctx.check()?;
            let bytes = name.as_bytes();
            if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
                return Ok(None);
            }
            path.push(name);
            match rustix::fs::statat(&self.dir, path.as_path(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat)
                    if rustix::fs::FileType::from_raw_mode(stat.st_mode)
                        == rustix::fs::FileType::Directory =>
                {
                    found = Some(stat_identity(&stat));
                }
                Ok(_) | Err(Errno::NOENT | Errno::NOTDIR) => return Ok(None),
                Err(errno) => return Err(FsError::from(io::Error::from(errno))),
            }
        }
        Ok(found)
    }

    /// The path the system keeps for this root: machine-local, for mapping
    /// a native path a user typed to a Ref, and never sent.
    pub fn real_path(&self) -> Result<Vec<u8>, FsError> {
        Ok(sys::fd_path(self.dir.as_fd())?)
    }

    /// The path the system gives for this root with no firmlink in it, on
    /// macOS: there the data volume's folders are named by their firmlinks
    /// (`/Users`, not `/System/Volumes/Data/Users`), which `real_path`
    /// keeps and `..` follows. None elsewhere, and where the system does
    /// not give it. Machine-local, never sent.
    pub fn path_without_firmlinks(&self) -> Option<Vec<u8>> {
        #[cfg(target_os = "macos")]
        {
            sys::fd_path_without_firmlinks(self.dir.as_fd()).ok()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// The folder the volume that holds this root is mounted at, as the
    /// system says, on macOS. None elsewhere, and where the system does not
    /// say. iOS is not asked: an app there must declare a reason for
    /// `fstatfs`, and none of those Apple lists is this one.
    pub fn volume(&self) -> Option<Vec<u8>> {
        #[cfg(target_os = "macos")]
        {
            let stat = rustix::fs::fstatfs(&self.dir).ok()?;
            let name: Vec<u8> = stat
                .f_mntonname
                .iter()
                .take_while(|c| **c != 0)
                .map(|c| c.to_ne_bytes()[0])
                .collect();
            (!name.is_empty()).then_some(name)
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// Opens the hidden folder `name` directly inside this root as a root
    /// of its own, named `source`, never through a symlink: the workspace's
    /// `.artidir/`, which only the core's settings reach. With `create`, it
    /// is made when absent.
    pub fn open_hidden(
        &self,
        ctx: &dyn Check,
        name: &str,
        source: SourceId,
        create: bool,
    ) -> Result<Root, FsError> {
        ctx.check()?;
        if !is_entry_name(name) || !name.starts_with('.') {
            return Err(FsError::InvalidName);
        }
        if create {
            match rustix::fs::mkdirat(&self.dir, name, Mode::RWXU | Mode::RWXG | Mode::RWXO) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(errno) => return Err(io::Error::from(errno).into()),
            }
        }
        // A symlink is refused (`ELOOP` under `O_NOFOLLOW`: `Forbidden`).
        open_child_dir(&self.dir, name).and_then(|dir| Root::of(source, dir))
    }

    /// Opens the folder at `rel` as a root of its own, named `source`: what
    /// is read through it never leaves that folder, as `artidir check` never
    /// leaves a folder it is given.
    pub fn subroot(&self, ctx: &dyn Check, rel: &Rel, source: SourceId) -> Result<Root, FsError> {
        let open = self.open_dir(ctx, rel)?;
        Ok(Root {
            source,
            dir: open.dir,
            identity: open.identity,
        })
    }

    /// The metadata and resolved Ref of a file or folder. A file need not be
    /// present locally.
    pub fn stat(&self, ctx: &dyn Check, rel: &Rel) -> Result<Meta, FsError> {
        for _ in 0..REOPEN_ATTEMPTS {
            if self.lookup(ctx, rel)?.is_dir() {
                return self.open_dir(ctx, rel)?.meta();
            }
            let file = self.open_regular(rel)?;
            if let Some(meta) = self.file_meta(&file)? {
                return Ok(meta);
            }
        }
        Err(FsError::Forbidden)
    }

    /// Opens a regular file for reading. Refuses folders, FIFOs, sockets,
    /// devices, and files whose content is not present locally.
    pub fn open_file(&self, ctx: &dyn Check, rel: &Rel) -> Result<OpenFile, FsError> {
        #[cfg(any(test, feature = "testing"))]
        OPENED_FROM_ROOT.with(|n| n.set(n.get() + 1));
        for _ in 0..REOPEN_ATTEMPTS {
            if self.lookup(ctx, rel)?.is_dir() {
                return Err(FsError::IsFolder);
            }
            let file = self.open_regular(rel)?;
            let Some(meta) = self.file_meta(&file)? else {
                continue;
            };
            if !meta.downloaded {
                return Err(FsError::NotDownloaded);
            }
            return Ok(OpenFile { file, meta });
        }
        Err(FsError::Forbidden)
    }

    /// Has the system bring the content of the file `seen` describes, when
    /// it is not on this machine, and waits at most `DownloadWaitSecs`
    /// (`spec/refs-and-storage.md` §3). It is asked for that file alone,
    /// where it was seen: one moved or replaced since is `NotDownloaded`,
    /// as one that did not come is.
    pub fn download(&self, ctx: &dyn Check, seen: &Meta) -> Result<(), FsError> {
        self.download_within(ctx, seen, Duration::from_secs(DOWNLOAD_WAIT_SECS))
    }

    fn download_within(&self, ctx: &dyn Check, seen: &Meta, wait: Duration) -> Result<(), FsError> {
        let rel = seen.resolved.rel();
        self.lookup(ctx, rel)?;
        let file = self.open_regular(rel)?;
        match self.file_meta(&file)? {
            Some(now) if (now.identity, &now.resolved) == (seen.identity, &seen.resolved) => {
                if now.downloaded {
                    return Ok(());
                }
                download::bring(ctx, file, wait)
            }
            _ => Err(FsError::NotDownloaded),
        }
    }

    /// Opens the regular file at `rel` for reading, as [`Root::open_file`]
    /// does, by its name in `folder`: the folder that `rel`'s parent
    /// reached, which the caller holds open, so that no folder above the
    /// file is resolved again (`spec/refs-and-storage.md` §3).
    ///
    /// The file is opened only when its name is a regular file, never
    /// through a symlink, and its resolved Ref is the path the system keeps
    /// for its descriptor, which must be `folder`'s resolved Ref and the
    /// name, as stored; looked up again in `folder`, the name must name the
    /// same device and inode. Anything else — a symlink, a name no longer
    /// there or in another spelling, a file replaced, a folder moved — is
    /// opened from the root as `open_file` opens it, so it answers as
    /// `open_file` does.
    pub fn open_file_in(
        &self,
        ctx: &dyn Check,
        folder: &OpenDir,
        rel: &Rel,
    ) -> Result<OpenFile, FsError> {
        match self.open_in(ctx, folder, rel)? {
            Some(open) => Ok(open),
            None => self.open_file(ctx, rel),
        }
    }

    /// The file at `rel` by its name in `folder`, as [`Root::open_file_in`]
    /// opens it; none when it cannot vouch for it, and the root must. Only
    /// a stop and a file not present locally are answered here.
    fn open_in(
        &self,
        ctx: &dyn Check,
        folder: &OpenDir,
        rel: &Rel,
    ) -> Result<Option<OpenFile>, FsError> {
        ctx.check()?;
        sys::refuse_downloads();
        let (Some(name), true) = (rel.name(), folder.resolved.source() == &self.source) else {
            return Ok(None);
        };
        let Ok(resolved) = folder.resolved.rel().join(name) else {
            return Ok(None);
        };
        let nofollow = AtFlags::SYMLINK_NOFOLLOW;
        // Only what the folder holds as a regular file is opened, so a FIFO
        // never blocks the open and a device is never acted on.
        let regular = |stat: &rustix::fs::Stat| {
            rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::RegularFile
        };
        match rustix::fs::statat(&folder.dir, name, nofollow) {
            Ok(stat) if regular(&stat) => {}
            _ => return Ok(None),
        }
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let Ok(fd) = rustix::fs::openat(&folder.dir, name, flags, Mode::empty()) else {
            return Ok(None);
        };
        let Ok(opened) = rustix::fs::fstat(&fd) else {
            return Ok(None);
        };
        if !regular(&opened) {
            return Ok(None);
        }
        // Where the file is, as the system keeps it: in the folder, still at
        // its Ref, under the name as stored.
        let (Ok(top), Ok(object)) = (sys::fd_path(self.dir.as_fd()), sys::fd_path(fd.as_fd()))
        else {
            return Ok(None);
        };
        if rel_below(&top, &object).as_ref() != Some(&resolved) {
            return Ok(None);
        }
        // And the name, looked up again in its folder, is still that file.
        match rustix::fs::statat(&folder.dir, name, nofollow) {
            Ok(again) if (again.st_dev, again.st_ino) == (opened.st_dev, opened.st_ino) => {}
            _ => return Ok(None),
        }
        let file = File::from(fd);
        let Ok(meta) = file
            .metadata()
            .map_err(FsError::from)
            .and_then(|meta| describe(&file, &meta, Ref::new(self.source.clone(), resolved)))
        else {
            return Ok(None);
        };
        if !meta.downloaded {
            return Err(FsError::NotDownloaded);
        }
        Ok(Some(OpenFile { file, meta }))
    }

    /// Opens a folder.
    pub fn open_dir(&self, ctx: &dyn Check, rel: &Rel) -> Result<OpenDir, FsError> {
        for _ in 0..REOPEN_ATTEMPTS {
            if !self.lookup(ctx, rel)?.is_dir() {
                return Err(FsError::NotAFolder);
            }
            let dir = readable(&self.dir.open_dir(path_of(rel))?)?;
            let meta = dir.dir_metadata()?;
            let Some(resolved) = self.resolve(dir.as_fd(), &meta)? else {
                continue;
            };
            return Ok(OpenDir {
                dir,
                resolved,
                identity: (meta.dev(), meta.ino()),
                born: born(&meta),
            });
        }
        Err(FsError::Forbidden)
    }

    /// Lists a folder, at most `max_entries` entries (hidden ones are not
    /// counted), sorted by name bytes.
    pub fn list(&self, ctx: &dyn Check, rel: &Rel, max_entries: usize) -> Result<Listing, FsError> {
        let open = self.open_dir(ctx, rel)?;
        self.entries(ctx, &open, rel, max_entries)
    }

    /// The entries of the folder `open`, opened at `rel`, as `list` gives
    /// them. Each is described by one look-up in the folder itself, and
    /// only a symlink by a look-up from the source root.
    fn entries(
        &self,
        ctx: &dyn Check,
        open: &OpenDir,
        rel: &Rel,
        max_entries: usize,
    ) -> Result<Listing, FsError> {
        let mut listing = Listing {
            resolved: open.resolved.clone(),
            entries: Vec::new(),
            skipped: 0,
            truncated: false,
        };
        for entry in open.dir.entries()? {
            ctx.check()?;
            let Ok(entry) = entry else {
                listing.skipped += 1;
                continue;
            };
            let name = entry.file_name();
            if name.as_bytes().starts_with(b".") {
                continue;
            }
            let Some(name) = name.to_str().filter(|name| rel.join(name).is_ok()) else {
                listing.skipped += 1;
                continue;
            };
            if listing.entries.len() == max_entries {
                listing.truncated = true;
                break;
            }
            let symlink = entry.file_type().is_ok_and(|t| t.is_symlink());
            let Ok(entry_rel) = open.resolved.rel().join(name) else {
                listing.skipped += 1;
                continue;
            };
            // What the entry itself is, as the listed folder holds it. A
            // symlink is resolved from the source root instead, not from
            // the listed folder: it may climb above the folder and still
            // stay inside. So is an entry that became one since the folder
            // was read, and one the folder cannot describe.
            let own = if symlink {
                None
            } else {
                entry
                    .metadata()
                    .ok()
                    .filter(|meta| !meta.file_type().is_symlink())
            };
            let described = match own {
                Some(meta) => Ok(meta),
                None => {
                    #[cfg(any(test, feature = "testing"))]
                    LOOKED_UP.with(|n| n.set(n.get() + 1));
                    self.dir.metadata(path_of(&entry_rel))
                }
            };
            let (kind, size, modified) = match described {
                Ok(meta) => (
                    entry_kind(meta.file_type()),
                    file_size(&meta),
                    meta.modified().ok(),
                ),
                Err(error) => match FsError::from(error) {
                    FsError::Forbidden => (EntryKind::Forbidden, 0, None),
                    _ => {
                        listing.skipped += 1;
                        continue;
                    }
                },
            };
            listing.entries.push(Listed {
                name: name.to_owned(),
                kind,
                symlink,
                size,
                modified: modified.map(cap_std::time::SystemTime::into_std),
            });
        }
        listing
            .entries
            .sort_unstable_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        Ok(listing)
    }

    /// Counts the regular files in the tree at `rel`, as far as `max`:
    /// past it, `(max, true)`. It takes the files a listing would — no
    /// hidden name, none a Ref cannot hold — and never follows a symlink,
    /// so each is counted once. Each folder is opened from `rel` one name
    /// at a time, and the kind of each entry comes from its folder, so no
    /// file is looked up or opened. Nothing at `rel` counts nothing, and
    /// neither does a folder that `allow` refuses where it resolves: only
    /// `rel` itself may be reached through an in-root symlink.
    pub fn count_files(
        &self,
        ctx: &dyn Check,
        rel: &Rel,
        max: u64,
        allow: &dyn Fn(&Ref) -> bool,
    ) -> Result<(u64, bool), FsError> {
        let top = match self.open_dir(ctx, rel) {
            Ok(open) => open,
            Err(FsError::NotFound | FsError::NotAFolder) => return Ok((0, false)),
            Err(error) => return Err(error),
        };
        if !allow(top.resolved()) {
            return Ok((0, false));
        }
        // As a listing of each folder stops, so a folder of folders cannot
        // fill the queue.
        let per_folder = usize::try_from(max.saturating_add(1)).unwrap_or(usize::MAX);
        let mut count = 0u64;
        let mut queue: std::collections::VecDeque<(Rel, Vec<String>)> =
            [(rel.clone(), Vec::new())].into();
        while let Some((folder, segments)) = queue.pop_front() {
            ctx.check()?;
            let Ok(dir) = open_segments(&top.dir, &segments) else {
                continue;
            };
            let Ok(entries) = dir.entries() else {
                continue;
            };
            let mut looked = 0;
            for entry in entries {
                ctx.check()?;
                let Ok(entry) = entry else {
                    continue;
                };
                let name = entry.file_name();
                if name.as_bytes().starts_with(b".") {
                    continue;
                }
                let Some(name) = name.to_str().filter(|name| folder.join(name).is_ok()) else {
                    continue;
                };
                if looked == per_folder {
                    break;
                }
                looked += 1;
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_file() {
                    count += 1;
                    if count > max {
                        return Ok((max, true));
                    }
                } else if kind.is_dir()
                    && let Ok(child) = folder.join(name)
                {
                    let mut below = segments.clone();
                    below.push(name.to_owned());
                    queue.push_back((child, below));
                }
            }
        }
        Ok((count, false))
    }

    /// Searches the root for temporary files and staged folders that writes
    /// left behind (`spec/cli.md` §2.1), never through a symlink: in every
    /// folder that is not hidden, and in the hidden folders at the top that
    /// `hidden` names; never inside a staged folder. It lists no folder
    /// `max_depth` levels down or deeper and looks at no more than
    /// `max_entries` entries, and says when it stopped. A folder that
    /// cannot be opened is passed over. Each folder is opened from the root
    /// one name at a time, so the search holds few descriptors however wide
    /// the tree. On the way it marks each folder that holds an entry named
    /// as one of `marks`, so a caller judges those without a walk of its
    /// own.
    pub fn leftovers(
        &self,
        ctx: &dyn Check,
        hidden: &[&str],
        marks: &[&str],
        max_depth: usize,
        max_entries: usize,
    ) -> Result<Leftovers, FsError> {
        let mut found = Vec::new();
        let mut marked = Vec::new();
        let mut truncated = false;
        let mut budget = max_entries;
        let mut queue: std::collections::VecDeque<Vec<String>> = [Vec::new()].into();
        'search: while let Some(segments) = queue.pop_front() {
            ctx.check()?;
            let Ok(dir) = open_segments(&self.dir, &segments) else {
                continue;
            };
            let Ok(entries) = dir.entries() else {
                continue;
            };
            let folder_text = if segments.is_empty() {
                ".".to_owned()
            } else {
                segments.join("/")
            };
            let mut marks_this = false;
            for entry in entries {
                ctx.check()?;
                let Ok(entry) = entry else {
                    continue;
                };
                if budget == 0 {
                    truncated = true;
                    if marks_this {
                        marked.push(folder_text);
                    }
                    break 'search;
                }
                budget -= 1;
                let (Some(name), Ok(file_type)) = (
                    entry.file_name().to_str().map(str::to_owned),
                    entry.file_type(),
                ) else {
                    continue;
                };
                if marks.iter().any(|mark| name.eq_ignore_ascii_case(mark)) {
                    marks_this = true;
                }
                if name.starts_with(STAGING_PREFIX) {
                    let Ok(meta) = entry.metadata() else {
                        continue;
                    };
                    let (kind, bytes) = if file_type.is_dir() {
                        let mut staged = segments.clone();
                        staged.push(name.clone());
                        let bytes = self.bytes_below(ctx, staged, &mut budget, &mut truncated)?;
                        (Kind::Folder, bytes)
                    } else if file_type.is_file() {
                        (Kind::File, meta.len())
                    } else {
                        continue;
                    };
                    found.push(Leftover {
                        folder: folder_text.clone(),
                        name,
                        kind,
                        bytes,
                        modified: meta
                            .modified()
                            .ok()
                            .map(cap_std::time::SystemTime::into_std),
                    });
                    continue;
                }
                let enters = file_type.is_dir()
                    && (!name.starts_with('.')
                        || (segments.is_empty() && hidden.contains(&name.as_str())));
                if !enters {
                    continue;
                }
                if segments.len() + 1 >= max_depth {
                    truncated = true;
                    continue;
                }
                let mut child = segments.clone();
                child.push(name);
                queue.push_back(child);
            }
            if marks_this {
                marked.push(folder_text);
            }
        }
        found.sort_by(|a, b| {
            (a.folder.as_bytes(), a.name.as_bytes()).cmp(&(b.folder.as_bytes(), b.name.as_bytes()))
        });
        marked.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        Ok(Leftovers {
            found,
            truncated,
            marked,
        })
    }

    /// The sum of the sizes of the files below the folder at `segments`,
    /// never through a symlink, taking each entry from `budget`.
    fn bytes_below(
        &self,
        ctx: &dyn Check,
        segments: Vec<String>,
        budget: &mut usize,
        truncated: &mut bool,
    ) -> Result<u64, FsError> {
        let mut total = 0u64;
        let mut stack = vec![segments];
        while let Some(segments) = stack.pop() {
            let Ok(dir) = open_segments(&self.dir, &segments) else {
                continue;
            };
            let Ok(entries) = dir.entries() else {
                continue;
            };
            for entry in entries {
                ctx.check()?;
                let Ok(entry) = entry else {
                    continue;
                };
                if *budget == 0 {
                    *truncated = true;
                    return Ok(total);
                }
                *budget -= 1;
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_file() {
                    total = total.saturating_add(entry.metadata().map_or(0, |m| m.len()));
                } else if file_type.is_dir()
                    && let Some(name) = entry.file_name().to_str()
                {
                    let mut child = segments.clone();
                    child.push(name.to_owned());
                    stack.push(child);
                }
            }
        }
        Ok(total)
    }

    /// The metadata of what `rel` reaches, following in-root symlinks,
    /// without opening it: opening a FIFO would block and opening a device
    /// may act on it.
    fn lookup(&self, ctx: &dyn Check, rel: &Rel) -> Result<Metadata, FsError> {
        ctx.check()?;
        sys::refuse_downloads();
        let meta = self.dir.metadata(path_of(rel))?;
        let file_type = meta.file_type();
        if file_type.is_dir() || file_type.is_file() {
            Ok(meta)
        } else {
            Err(FsError::NotRegular)
        }
    }

    /// Opens what `lookup` found to be a regular file, without blocking, and
    /// checks that it still is one.
    fn open_regular(&self, rel: &Rel) -> Result<File, FsError> {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .custom_flags(OFlags::NONBLOCK.bits() as i32);
        let file = self.dir.open_with(path_of(rel), &options)?;
        let file_type = file.metadata()?.file_type();
        if file_type.is_dir() {
            Err(FsError::IsFolder)
        } else if file_type.is_file() {
            Ok(file)
        } else {
            Err(FsError::NotRegular)
        }
    }

    /// The metadata of an open file; none when it was replaced or moved
    /// since it was opened.
    fn file_meta(&self, file: &File) -> Result<Option<Meta>, FsError> {
        let meta = file.metadata()?;
        match self.resolve(file.as_fd(), &meta)? {
            Some(resolved) => describe(file, &meta, resolved).map(Some),
            None => Ok(None),
        }
    }

    /// The Ref of the object held open by `fd`: its path as the system keeps
    /// it, below the root's own, naming the same device and inode now.
    ///
    /// None when the path no longer names that object: another writer
    /// replaced it (an atomic save renames a new file over it) or moved it
    /// since it was opened, and the caller opens it again. A path outside
    /// the root, hidden, or not a valid Ref is `Forbidden`.
    fn resolve(&self, fd: BorrowedFd<'_>, identity: &Metadata) -> Result<Option<Ref>, FsError> {
        let root = sys::fd_path(self.dir.as_fd())?;
        let object = sys::fd_path(fd)?;
        let rel = rel_below(&root, &object).ok_or(FsError::Forbidden)?;
        match self
            .dir
            .symlink_metadata(path_of(&rel))
            .map_err(FsError::from)
        {
            Ok(named) if (named.dev(), named.ino()) == (identity.dev(), identity.ino()) => {
                Ok(Some(Ref::new(self.source.clone(), rel)))
            }
            Ok(_) | Err(FsError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl OpenDir {
    pub fn resolved(&self) -> &Ref {
        &self.resolved
    }

    /// The open folder itself, for the core's watcher: what it lists and
    /// asks the system to watch is this folder, never one reached again by
    /// a path.
    pub fn as_dir(&self) -> &Dir {
        &self.dir
    }

    /// The path the system keeps for this folder: machine-local, for the
    /// core's watcher, and never sent.
    pub fn real_path(&self) -> Result<Vec<u8>, FsError> {
        Ok(sys::fd_path(self.dir.as_fd())?)
    }

    /// The name this folder keeps for its entry `name`, whichever spelling
    /// found it, never following a symlink: a volume that folds case, or
    /// Unicode's forms, finds an entry renamed to another spelling by the
    /// old one. None when nothing is at `name`. Only APFS and HFS+ are
    /// asked, in one `getattrlistat` that opens nothing; any other volume,
    /// as exFAT, FAT, or an SMB share, may give back the spelling it was
    /// asked by, and is `Io(Unsupported)`. Machine-local, for the core's
    /// watcher, and never sent.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn spelling(
        &self,
        ctx: &dyn Check,
        name: &str,
    ) -> Result<Option<std::ffi::OsString>, FsError> {
        use std::os::unix::ffi::OsStringExt;
        ctx.check()?;
        sys::refuse_downloads();
        if !is_entry_name(name) {
            return Err(FsError::InvalidName);
        }
        if !sys::keeps_names(self.dir.as_fd())? {
            return Err(FsError::Io(io::ErrorKind::Unsupported));
        }
        let asked = std::ffi::CString::new(name).map_err(|_| FsError::InvalidName)?;
        match sys::kept_name(self.dir.as_fd(), &asked) {
            Ok(kept) => Ok(Some(std::ffi::OsString::from_vec(kept))),
            Err(error) if error.raw_os_error() == Some(Errno::NOENT.raw_os_error()) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn meta(&self) -> Result<Meta, FsError> {
        let meta = self.dir.dir_metadata()?;
        Ok(Meta {
            kind: Kind::Folder,
            size: 0,
            modified: meta
                .modified()
                .ok()
                .map(cap_std::time::SystemTime::into_std),
            downloaded: true,
            mode: 0,
            identity: self.identity,
            changed: (meta.ctime(), meta.ctime_nsec()),
            resolved: self.resolved.clone(),
        })
    }

    /// The folder's (device, inode): the same for every Ref that reaches it.
    pub fn identity(&self) -> (u64, u64) {
        self.identity
    }

    /// When the folder came to be, read when it was opened: none where the
    /// system gives no birth time.
    pub fn born(&self) -> Option<Born> {
        self.born
    }

    /// The regular files directly in this folder, at most `max`, and
    /// whether the listing stopped there or missed an entry it could not
    /// read, so that it may not hold them all: names a Ref can hold, none hidden,
    /// never a symlink. Each kind comes from the folder's own entries, so no
    /// name is resolved from the root; with `meta`, each size and date come
    /// from a look-up of that name in this folder alone. For folders only
    /// the core writes, such as machine state's history, where a listing
    /// would look up each of tens of thousands of entries and this, unless
    /// `meta` asks, looks up none.
    pub fn files(
        &self,
        ctx: &dyn Check,
        max: usize,
        meta: bool,
    ) -> Result<(Vec<Listed>, bool), FsError> {
        let mut files = Vec::new();
        let mut missed = false;
        for entry in self.dir.entries()? {
            ctx.check()?;
            let Ok(entry) = entry else {
                missed = true;
                continue;
            };
            let name = entry.file_name();
            if name.as_bytes().starts_with(b".") {
                continue;
            }
            let Some(name) = name
                .to_str()
                .filter(|name| self.resolved.rel().join(name).is_ok())
            else {
                continue;
            };
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            if files.len() == max {
                return Ok((files, true));
            }
            let (size, modified) = if meta {
                let Ok(found) = entry.metadata() else {
                    continue;
                };
                (
                    file_size(&found),
                    found
                        .modified()
                        .ok()
                        .map(cap_std::time::SystemTime::into_std),
                )
            } else {
                (0, None)
            };
            files.push(Listed {
                name: name.to_owned(),
                kind: EntryKind::File,
                symlink: false,
                size,
                modified,
            });
        }
        Ok((files, missed))
    }

    /// Takes this open folder's exclusive `flock` without waiting: false
    /// when another holder has it. Closing the folder releases it. A volume
    /// that keeps no locks is `Io(Unsupported)` on every system.
    pub fn try_lock(&self, ctx: &dyn Check) -> Result<bool, FsError> {
        ctx.check()?;
        lock_answer(rustix::fs::flock(
            &self.dir,
            FlockOperation::NonBlockingLockExclusive,
        ))
    }

    /// Whether `name` in this folder is a symlink, never following it.
    pub fn is_link(&self, ctx: &dyn Check, name: &str) -> Result<bool, FsError> {
        ctx.check()?;
        Ok(self.dir.symlink_metadata(name)?.file_type().is_symlink())
    }

    /// Opens the regular file `name` in this folder for reading, never
    /// through a symlink.
    pub fn open_file(&self, ctx: &dyn Check, name: &str) -> Result<OpenFile, FsError> {
        ctx.check()?;
        let rel = self
            .resolved
            .rel()
            .join(name)
            .map_err(|_| FsError::InvalidName)?;
        let file_type = self.dir.symlink_metadata(name)?.file_type();
        if file_type.is_symlink() {
            return Err(FsError::Forbidden);
        } else if file_type.is_dir() {
            return Err(FsError::IsFolder);
        } else if !file_type.is_file() {
            return Err(FsError::NotRegular);
        }
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd =
            rustix::fs::openat(&self.dir, name, flags, Mode::empty()).map_err(io::Error::from)?;
        let file = File::from(fd);
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(FsError::NotRegular);
        }
        let meta = describe(&file, &meta, Ref::new(self.resolved.source().clone(), rel))?;
        if !meta.downloaded {
            return Err(FsError::NotDownloaded);
        }
        Ok(OpenFile { file, meta })
    }

    /// Creates the file `name` for writing, failing if anything, even a
    /// symlink, is already there. `name` may be hidden (a temporary file).
    pub fn create_new(&self, ctx: &dyn Check, name: &str, mode: u32) -> Result<File, FsError> {
        ctx.check()?;
        if !is_entry_name(name) {
            return Err(FsError::InvalidName);
        }
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let owner_only = Mode::RUSR | Mode::WUSR;
        let fd = rustix::fs::openat(&self.dir, name, flags, owner_only).map_err(io::Error::from)?;
        let file = File::from(fd);
        file.set_permissions(Permissions::from_mode(mode & 0o7777))?;
        Ok(file)
    }

    /// Renames the entry `from` to `to` in this folder, replacing `to`.
    pub fn rename(&self, ctx: &dyn Check, from: &str, to: &str) -> Result<(), FsError> {
        ctx.check()?;
        if !is_entry_name(from) || Rel::root().join(to).is_err() {
            return Err(FsError::InvalidName);
        }
        rustix::fs::renameat(&self.dir, from, &self.dir, to).map_err(io::Error::from)?;
        Ok(())
    }

    /// Removes the file (or symlink) `name` from this folder; never a folder.
    pub fn remove_file(&self, ctx: &dyn Check, name: &str) -> Result<(), FsError> {
        ctx.check()?;
        if !is_entry_name(name) {
            return Err(FsError::InvalidName);
        }
        rustix::fs::unlinkat(&self.dir, name, AtFlags::empty()).map_err(io::Error::from)?;
        Ok(())
    }

    /// Creates the folder `name` in this folder; `Exists` if anything is
    /// already there.
    pub fn create_dir(&self, ctx: &dyn Check, name: &str) -> Result<(), FsError> {
        ctx.check()?;
        if Rel::root().join(name).is_err() {
            return Err(FsError::InvalidName);
        }
        rustix::fs::mkdirat(&self.dir, name, Mode::RWXU | Mode::RWXG | Mode::RWXO)
            .map_err(io::Error::from)?;
        Ok(())
    }

    /// Makes the folder `name` in this folder, if nothing is there, and
    /// sets it readable, writable, and searchable by its owner alone,
    /// whatever the umask: a folder of machine state that holds what
    /// others must not read. A link there is never followed.
    pub fn make_private_dir(&self, ctx: &dyn Check, name: &str) -> Result<(), FsError> {
        ctx.check()?;
        if Rel::root().join(name).is_err() {
            return Err(FsError::InvalidName);
        }
        match rustix::fs::mkdirat(&self.dir, name, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(errno) => return Err(io::Error::from(errno).into()),
        }
        let dir = open_child_dir(&self.dir, name)?;
        rustix::fs::fchmod(&dir, Mode::RWXU).map_err(io::Error::from)?;
        Ok(())
    }

    /// Creates the folder `name` — a hidden temporary name — in this folder
    /// and opens it, to stage a new tree that a no-replace rename publishes
    /// (`spec/refs-and-storage.md` §5.2).
    pub fn create_staging(&self, ctx: &dyn Check, name: &str) -> Result<Staging, FsError> {
        ctx.check()?;
        if !is_entry_name(name) || !name.starts_with('.') {
            return Err(FsError::InvalidName);
        }
        rustix::fs::mkdirat(&self.dir, name, Mode::RWXU | Mode::RWXG | Mode::RWXO)
            .map_err(io::Error::from)?;
        Ok(Staging {
            dir: open_child_dir(&self.dir, name)?,
        })
    }

    /// Removes the folder `name` and everything in it, never following a
    /// symlink: only for a staging folder the core made and did not publish.
    pub fn remove_staging(&self, ctx: &dyn Check, name: &str) -> Result<(), FsError> {
        ctx.check()?;
        if !is_entry_name(name) || !name.starts_with('.') {
            return Err(FsError::InvalidName);
        }
        self.dir.remove_dir_all(name)?;
        Ok(())
    }

    /// Whether anything, even a symlink, is at `name` in this folder: what
    /// would make a no-replace rename to it fail.
    pub fn holds(&self, ctx: &dyn Check, name: &str) -> Result<bool, FsError> {
        ctx.check()?;
        match self.dir.symlink_metadata(name) {
            Ok(_) => Ok(true),
            Err(error) => match FsError::from(error) {
                FsError::NotFound => Ok(false),
                error => Err(error),
            },
        }
    }

    /// Renames the entry `from` to `to` in this folder without ever
    /// replacing `to` (`spec/refs-and-storage.md` §5.2). `from` may be a
    /// hidden temporary name; `to` must be a name a Ref can hold.
    pub fn rename_no_replace(&self, ctx: &dyn Check, from: &str, to: &str) -> Result<(), FsError> {
        ctx.check()?;
        if !is_entry_name(from) || Rel::root().join(to).is_err() {
            return Err(FsError::InvalidName);
        }
        sys::rename_no_replace(self.dir.as_fd(), from, to).map_err(|error| {
            // ENOTSUP and EOPNOTSUPP are one value on Linux and two on macOS.
            let unsupported = [Errno::NOSYS, Errno::INVAL, Errno::NOTSUP, Errno::OPNOTSUPP];
            match Errno::from_io_error(&error) {
                Some(errno) if unsupported.contains(&errno) => FsError::Unsupported,
                _ => FsError::from(error),
            }
        })
    }

    /// Flushes this folder's entries, for example after a rename.
    pub fn sync(&self, ctx: &dyn Check, durability: Durability) -> Result<(), FsError> {
        sync(ctx, &self.dir, durability)
    }
}

/// A folder inside a staging tree: not yet published, so it has no Ref.
/// Names in it are names a Ref can hold, and nothing in it is followed
/// through a symlink.
#[derive(Debug)]
pub struct Staging {
    dir: Dir,
}

impl Staging {
    /// Opens the folder `name` in this one, creating it when absent.
    pub fn folder(&self, ctx: &dyn Check, name: &str) -> Result<Staging, FsError> {
        ctx.check()?;
        if Rel::root().join(name).is_err() {
            return Err(FsError::InvalidName);
        }
        match rustix::fs::mkdirat(&self.dir, name, Mode::RWXU | Mode::RWXG | Mode::RWXO) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(errno) => return Err(io::Error::from(errno).into()),
        }
        Ok(Staging {
            dir: open_child_dir(&self.dir, name)?,
        })
    }

    /// This folder again, as a second handle.
    pub fn again(&self, ctx: &dyn Check) -> Result<Staging, FsError> {
        ctx.check()?;
        Ok(Staging {
            dir: open_child_dir(&self.dir, ".")?,
        })
    }

    /// Creates the file `name` for writing; `Exists` if anything is there.
    pub fn create_file(&self, ctx: &dyn Check, name: &str, mode: u32) -> Result<File, FsError> {
        ctx.check()?;
        if Rel::root().join(name).is_err() {
            return Err(FsError::InvalidName);
        }
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let owner_only = Mode::RUSR | Mode::WUSR;
        let fd = rustix::fs::openat(&self.dir, name, flags, owner_only).map_err(io::Error::from)?;
        let file = File::from(fd);
        file.set_permissions(Permissions::from_mode(mode & 0o7777))?;
        Ok(file)
    }

    /// Flushes this folder's entries.
    pub fn sync(&self, ctx: &dyn Check, durability: Durability) -> Result<(), FsError> {
        sync(ctx, &self.dir, durability)
    }
}

/// Opens the folder `name` in `parent` for reading, never through a symlink.
fn open_child_dir(parent: &Dir, name: &str) -> Result<Dir, FsError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(parent, name, flags, Mode::empty()).map_err(io::Error::from)?;
    Ok(Dir::from(fd))
}

/// Opens the folder at `segments` below `dir` for reading, one name at a
/// time and never through a symlink; `dir` itself when there are none.
fn open_segments(dir: &Dir, segments: &[String]) -> Result<Dir, FsError> {
    let mut current = readable(dir)?;
    for segment in segments {
        current = open_child_dir(&current, segment)?;
    }
    Ok(current)
}

/// The path the system keeps for `path`: the deepest of its folders that is
/// there, opened and resolved, and the names below it joined as given, so a
/// link at the last one is not followed, and a file has one before it or its
/// folders are made. None when a folder cannot be opened for another reason
/// than that it is not there, or when `..` comes after one that is not.
pub fn real_path_of(path: &Path) -> Option<Vec<u8>> {
    use std::path::Component;
    let mut folder = path;
    let mut below = Vec::new();
    // The last name is never opened: what it names may be a file or a link.
    if let (Some(Component::Normal(name)), Some(parent)) =
        (path.components().next_back(), path.parent())
    {
        below.push(name);
        folder = parent;
    }
    let dir = loop {
        let named = if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        };
        match Dir::open_ambient_dir(named, cap_std::ambient_authority()) {
            Ok(dir) => break dir,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(Component::Normal(name)) = folder.components().next_back() else {
                    return None;
                };
                below.push(name);
                folder = folder.parent()?;
            }
            Err(_) => return None,
        }
    };
    let mut real = sys::fd_path(dir.as_fd()).ok()?;
    for name in below.iter().rev() {
        if !real.ends_with(b"/") {
            real.push(b'/');
        }
        real.extend_from_slice(name.as_bytes());
    }
    Some(real)
}

/// Creates a machine-state folder and its missing parents (never a source
/// root, which the user picks and artidir never creates).
pub fn create_dir_all(ctx: &dyn Check, path: &Path) -> Result<(), FsError> {
    ctx.check()?;
    Dir::create_ambient_dir_all(path, cap_std::ambient_authority())?;
    Ok(())
}

/// [`create_dir_all`], then the last folder set readable, writable, and
/// searchable by its owner alone, whatever the umask; never through a
/// link at its own name.
pub fn create_private_dir_all(ctx: &dyn Check, path: &Path) -> Result<(), FsError> {
    create_dir_all(ctx, path)?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = rustix::fs::open(path, flags, Mode::empty()).map_err(io::Error::from)?;
    rustix::fs::fchmod(&dir, Mode::RWXU).map_err(io::Error::from)?;
    Ok(())
}

/// Flushes an open file or folder to the given durability.
pub fn sync(ctx: &dyn Check, fd: impl AsFd, durability: Durability) -> Result<(), FsError> {
    ctx.check()?;
    match durability {
        Durability::Ordered => sys::sync_ordered(fd.as_fd())?,
        Durability::Full => sys::sync_full(fd.as_fd())?,
    }
    Ok(())
}

/// One entry name: not empty, not `.` or `..`, without `/` or NUL. Hidden
/// names pass, for temporary files.
fn is_entry_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// Whether a test says the file `meta` describes is not on this machine.
#[cfg(any(test, feature = "testing"))]
fn sent_away(meta: &Metadata) -> bool {
    away::holds((meta.dev(), meta.ino()))
}

#[cfg(not(any(test, feature = "testing")))]
fn sent_away(_: &Metadata) -> bool {
    false
}

fn describe(file: &File, meta: &Metadata, resolved: Ref) -> Result<Meta, FsError> {
    Ok(Meta {
        kind: Kind::File,
        size: meta.len(),
        modified: meta
            .modified()
            .ok()
            .map(cap_std::time::SystemTime::into_std),
        downloaded: !sys::is_dataless(file.as_fd())? && !sent_away(meta),
        mode: meta.mode() & 0o7777,
        identity: (meta.dev(), meta.ino()),
        changed: (meta.ctime(), meta.ctime_nsec()),
        resolved,
    })
}

/// The same folder, open for reading. On Linux `cap-std` may hold a folder
/// with `O_PATH`, which can be neither flushed, locked, nor read.
fn readable(dir: &Dir) -> Result<Dir, FsError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, ".", flags, Mode::empty()).map_err(io::Error::from)?;
    Ok(Dir::from(fd))
}

fn entry_kind(file_type: FileType) -> EntryKind {
    if file_type.is_dir() {
        EntryKind::Folder
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

fn file_size(meta: &Metadata) -> u64 {
    if meta.is_file() { meta.len() } else { 0 }
}

/// The rel of `object` below `root`, both absolute paths the system reports;
/// none when it is not below the root or cannot be a Ref.
pub fn rel_below(root: &[u8], object: &[u8]) -> Option<Rel> {
    if object == root {
        return Some(Rel::root());
    }
    let rest = object.strip_prefix(root)?;
    let rest = if root.ends_with(b"/") {
        rest
    } else {
        rest.strip_prefix(b"/")?
    };
    Rel::parse(std::str::from_utf8(rest).ok()?).ok()
}

#[cfg(test)]
mod tests;
