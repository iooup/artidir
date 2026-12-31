//! Platform calls for `artidir-fs`: the path of an open descriptor, the
//! flushes, the no-replace rename, cloud placeholders, and access control
//! lists. The only module in the workspace that may allow unsafe code
//! (`ARCHITECTURE.md` §4); it does so for `fcntl(F_BARRIERFSYNC)`,
//! `fcntl(F_GETPATH_NOFIRMLINK)`, `getattrlistat`, the I/O policy calls,
//! and the ACL calls on macOS, which `rustix` does not wrap. iOS, where the iOS app links the
//! core in-process, takes the same calls but `F_GETPATH_NOFIRMLINK`, which
//! the core makes on macOS alone: its SDK declares every one of them
//! (decision 22).

use rustix::fs::RenameFlags;
use std::ffi::OsStr;
use std::io;
use std::os::fd::BorrowedFd;

#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux")))]
compile_error!("artidir-fs supports macOS, iOS, and Linux");

/// Renames `from` to `to`, both names in `dir`, failing with `EEXIST`
/// rather than replacing: `renameatx_np(RENAME_EXCL)` on macOS,
/// `renameat2(RENAME_NOREPLACE)` on Linux.
pub(super) fn rename_no_replace(dir: BorrowedFd<'_>, from: &str, to: &str) -> io::Result<()> {
    rustix::fs::renameat_with(dir, from, dir, to, RenameFlags::NOREPLACE).map_err(io::Error::from)
}

/// The same from one folder into another: `from` in `from_dir` becomes `to`
/// in `to_dir`, or `EEXIST` when `to` is taken.
pub(super) fn rename_no_replace_into(
    from_dir: BorrowedFd<'_>,
    from: &OsStr,
    to_dir: BorrowedFd<'_>,
    to: &OsStr,
) -> io::Result<()> {
    rustix::fs::renameat_with(from_dir, from, to_dir, to, RenameFlags::NOREPLACE)
        .map_err(io::Error::from)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(super) use darwin::*;
#[cfg(any(target_os = "ios", test, feature = "testing"))]
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use darwin::{Fired, Kqueue, open_for_events};
#[cfg(target_os = "linux")]
pub(super) use linux::*;

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod darwin {
    use std::cell::Cell;
    use std::ffi::{CStr, c_char, c_int, c_ulong, c_void};
    use std::io;
    use std::os::fd::{AsRawFd, BorrowedFd};
    use std::ptr;

    /// `<sys/fcntl.h>`: fsync plus a barrier, so earlier writes reach the
    /// drive before later ones.
    const F_BARRIERFSYNC: c_int = 85;
    /// `<sys/fcntl.h>`: the path of a descriptor with no firmlink in it.
    #[cfg(target_os = "macos")]
    const F_GETPATH_NOFIRMLINK: c_int = 102;
    /// `<sys/param.h>`: the longest path, its closing NUL included.
    #[cfg(target_os = "macos")]
    const MAXPATHLEN: usize = 1024;
    /// `<sys/stat.h>`: the file's content is not present locally.
    const SF_DATALESS: u32 = 0x4000_0000;
    /// `<sys/resource.h>`.
    const IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES: c_int = 3;
    const IOPOL_SCOPE_THREAD: c_int = 1;
    const IOPOL_MATERIALIZE_DATALESS_FILES_OFF: c_int = 1;
    const IOPOL_MATERIALIZE_DATALESS_FILES_ON: c_int = 2;

    /// Whether an error is the one an access to a dataless file returns once
    /// materialization is off for the thread.
    pub(crate) fn is_not_downloaded(errno: rustix::io::Errno) -> bool {
        errno == rustix::io::Errno::DEADLK
    }

    /// `<sys/attr.h>`: the bitmaps a `struct attrlist` holds.
    const ATTR_BIT_MAP_COUNT: u16 = 5;
    /// `<sys/attr.h>`: an entry's name, as its folder keeps it.
    const ATTR_CMN_NAME: u32 = 0x0000_0001;
    /// `<unistd.h>`: a symlink is asked about, never followed.
    const FSOPT_NOFOLLOW: c_ulong = 0x0000_0001;
    /// An `ATTR_CMN_NAME` answer: its length (4 bytes), the name's
    /// `attrreference_t` (8), and the name, at most `NAME_MAX` characters
    /// of UTF-8 with its closing NUL.
    const NAME_ANSWER_MAX: usize = 4 + 8 + 1024;

    /// `<sys/attr.h>`: `struct attrlist`.
    #[repr(C)]
    struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }

    /// `<sys/acl.h>`: the one ACL type macOS keeps.
    const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;
    const ACL_FIRST_ENTRY: c_int = 0;

    #[expect(unsafe_code)]
    unsafe extern "C" {
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn setiopolicy_np(iotype: c_int, scope: c_int, policy: c_int) -> c_int;
        #[cfg(test)]
        fn getiopolicy_np(iotype: c_int, scope: c_int) -> c_int;
        fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
        fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
        fn acl_init(count: c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, entry_id: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_free(object: *mut c_void) -> c_int;
        fn getattrlistat(
            fd: c_int,
            path: *const c_char,
            attr_list: *mut AttrList,
            attr_buf: *mut c_void,
            attr_buf_size: usize,
            options: c_ulong,
        ) -> c_int;
    }

    /// The name the folder `dir` keeps for its entry `name`, whichever
    /// spelling found it, never following a symlink: one `getattrlistat`
    /// for `ATTR_CMN_NAME`, which opens nothing.
    pub(crate) fn kept_name(dir: BorrowedFd<'_>, name: &CStr) -> io::Result<Vec<u8>> {
        let mut list = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_NAME,
            volattr: 0,
            dirattr: 0,
            fileattr: 0,
            forkattr: 0,
        };
        let mut answer = [0u8; NAME_ANSWER_MAX];
        // SAFETY: the borrow keeps the folder's descriptor open for the
        // call; `name` is a NUL-terminated string, `list` a valid
        // `struct attrlist`, and getattrlistat writes at most
        // `answer.len()` bytes into `answer`, which outlives the call.
        #[expect(unsafe_code)]
        let result = unsafe {
            getattrlistat(
                dir.as_raw_fd(),
                name.as_ptr(),
                &raw mut list,
                answer.as_mut_ptr().cast(),
                answer.len(),
                FSOPT_NOFOLLOW,
            )
        };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        name_in(&answer).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
    }

    /// The name an `ATTR_CMN_NAME` answer holds: after the answer's length,
    /// an `attrreference_t` whose offset counts from its own start, to the
    /// name and its closing NUL. None when the length, the offset, or the
    /// name's length falls outside the answer, or the NUL is missing.
    pub(super) fn name_in(answer: &[u8]) -> Option<Vec<u8>> {
        let word = |at: usize| -> Option<[u8; 4]> { answer.get(at..at + 4)?.try_into().ok() };
        let length = usize::try_from(u32::from_ne_bytes(word(0)?)).ok()?;
        let answer = answer.get(..length)?;
        let offset = usize::try_from(i32::from_ne_bytes(word(4)?)).ok()?;
        let size = usize::try_from(u32::from_ne_bytes(word(8)?)).ok()?;
        let start = offset.checked_add(4)?;
        let name = answer.get(start..start.checked_add(size)?)?;
        let name = name.strip_suffix(&[0])?;
        (!name.is_empty()).then(|| name.to_vec())
    }

    /// Whether the volume that holds `dir` names an entry by the name it
    /// keeps, however the entry was looked up: APFS and HFS+ do. Others,
    /// as exFAT, FAT, or an SMB share, may give back from the system's name
    /// cache the spelling an entry was looked up by.
    pub(crate) fn keeps_names(dir: BorrowedFd<'_>) -> io::Result<bool> {
        let stat = rustix::fs::fstatfs(dir)?;
        let kind: Vec<u8> = stat
            .f_fstypename
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| c.to_ne_bytes()[0])
            .collect();
        Ok(kind == b"apfs" || kind == b"hfs")
    }

    /// Whether an error means the filesystem keeps no ACLs, so none exists.
    fn no_acls(error: &io::Error) -> bool {
        [rustix::io::Errno::NOTSUP, rustix::io::Errno::OPNOTSUPP]
            .iter()
            .any(|errno| error.raw_os_error() == Some(errno.raw_os_error()))
    }

    /// Whether an open file's access control list has any entry. A
    /// filesystem without ACLs has none.
    pub(crate) fn has_acl(fd: BorrowedFd<'_>) -> io::Result<bool> {
        // SAFETY: acl_get_fd_np reads the ACL of a descriptor the borrow
        // keeps open, and returns a new ACL the caller frees, or null with
        // errno set.
        #[expect(unsafe_code)]
        let acl = unsafe { acl_get_fd_np(fd.as_raw_fd(), ACL_TYPE_EXTENDED) };
        if acl.is_null() {
            let error = io::Error::last_os_error();
            let none = error.raw_os_error() == Some(rustix::io::Errno::NOENT.raw_os_error());
            return if none || no_acls(&error) {
                Ok(false)
            } else {
                Err(error)
            };
        }
        let mut entry = ptr::null_mut();
        // SAFETY: `acl` is the valid ACL acl_get_fd_np returned, and `entry`
        // a valid place for the entry it points to.
        #[expect(unsafe_code)]
        let first = unsafe { acl_get_entry(acl, ACL_FIRST_ENTRY, &raw mut entry) };
        // SAFETY: `acl` came from acl_get_fd_np and is freed once, after
        // its last use.
        #[expect(unsafe_code)]
        unsafe {
            acl_free(acl)
        };
        Ok(first == 0)
    }

    /// Removes every entry of an open file's access control list, such as
    /// one it inherited from its folder.
    pub(crate) fn strip_acl(fd: BorrowedFd<'_>) -> io::Result<()> {
        // SAFETY: acl_init allocates an empty ACL, or returns null with
        // errno set.
        #[expect(unsafe_code)]
        let empty = unsafe { acl_init(0) };
        if empty.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the borrow keeps the descriptor open for the call, and
        // `empty` is a valid ACL.
        #[expect(unsafe_code)]
        let result = unsafe { acl_set_fd_np(fd.as_raw_fd(), empty, ACL_TYPE_EXTENDED) };
        let error = io::Error::last_os_error();
        // SAFETY: `empty` came from acl_init and is freed once, after its
        // last use.
        #[expect(unsafe_code)]
        unsafe {
            acl_free(empty)
        };
        if result == 0 || no_acls(&error) {
            Ok(())
        } else {
            Err(error)
        }
    }

    thread_local! {
        static REFUSING: Cell<bool> = const { Cell::new(false) };
    }

    /// Makes this thread's accesses to dataless files fail with
    /// `NOT_DOWNLOADED` instead of blocking until a download ends
    /// (`spec/refs-and-storage.md` §3). Idempotent and cheap after the first
    /// call on a thread.
    pub(crate) fn refuse_downloads() {
        REFUSING.with(|refusing| {
            if refusing.get() {
                return;
            }
            refusing.set(materialize(IOPOL_MATERIALIZE_DATALESS_FILES_OFF));
        });
    }

    /// Lets this thread's reads of dataless files download them, each
    /// blocking until its download ends: for the thread that brings one
    /// file (`download`), whatever the process's policy is.
    pub(crate) fn allow_downloads() {
        materialize(IOPOL_MATERIALIZE_DATALESS_FILES_ON);
    }

    /// Sets what this thread's accesses to dataless files do; false when
    /// the system refused.
    fn materialize(policy: c_int) -> bool {
        // SAFETY: setiopolicy_np takes three integers, touches only this
        // thread's I/O policy, and reports failure through its result.
        #[expect(unsafe_code)]
        let result = unsafe {
            setiopolicy_np(
                IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
                IOPOL_SCOPE_THREAD,
                policy,
            )
        };
        result == 0
    }

    /// Whether this thread refuses to download dataless files.
    #[cfg(test)]
    pub(crate) fn refusing_downloads() -> bool {
        // SAFETY: getiopolicy_np takes two integers and reads only this
        // thread's I/O policy.
        #[expect(unsafe_code)]
        let policy = unsafe {
            getiopolicy_np(
                IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
                IOPOL_SCOPE_THREAD,
            )
        };
        policy == IOPOL_MATERIALIZE_DATALESS_FILES_OFF
    }

    /// The absolute path the system holds for an open descriptor
    /// (`F_GETPATH`).
    pub(crate) fn fd_path(fd: BorrowedFd<'_>) -> io::Result<Vec<u8>> {
        Ok(rustix::fs::getpath(fd)?.into_bytes())
    }

    /// The absolute path of an open descriptor with no firmlink in it
    /// (`F_GETPATH_NOFIRMLINK`): a folder of the data volume by its path
    /// through `/System/Volumes/Data`, and a volume mounted in one of them
    /// (`/Volumes/X`) too.
    #[cfg(target_os = "macos")]
    pub(crate) fn fd_path_without_firmlinks(fd: BorrowedFd<'_>) -> io::Result<Vec<u8>> {
        let mut path = vec![0u8; MAXPATHLEN];
        // SAFETY: F_GETPATH_NOFIRMLINK writes at most MAXPATHLEN bytes, its
        // closing NUL included, into the buffer, which outlives the call;
        // the borrow keeps the descriptor open for it.
        #[expect(unsafe_code)]
        let result = unsafe { fcntl(fd.as_raw_fd(), F_GETPATH_NOFIRMLINK, path.as_mut_ptr()) };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        let end = path.iter().position(|b| *b == 0).unwrap_or(path.len());
        path.truncate(end);
        Ok(path)
    }

    /// Whether an open file's content is absent locally (an iCloud Drive
    /// placeholder, for example).
    pub(crate) fn is_dataless(fd: BorrowedFd<'_>) -> io::Result<bool> {
        Ok(dataless(rustix::fs::fstat(fd)?.st_flags))
    }

    pub(crate) fn dataless(flags: u32) -> bool {
        flags & SF_DATALESS != 0
    }

    /// Orders the descriptor's writes before later ones
    /// (`F_BARRIERFSYNC`), falling back to `fsync` where the filesystem
    /// does not support it.
    pub(crate) fn sync_ordered(fd: BorrowedFd<'_>) -> io::Result<()> {
        // SAFETY: F_BARRIERFSYNC takes no argument and only flushes the
        // descriptor, which the borrow keeps open for the call.
        #[expect(unsafe_code)]
        let result = unsafe { fcntl(fd.as_raw_fd(), F_BARRIERFSYNC) };
        if result == -1 {
            rustix::fs::fsync(fd)?;
        }
        Ok(())
    }

    /// Flushes the descriptor through the drive's cache (`F_FULLFSYNC`),
    /// falling back to `fsync` where the filesystem does not support it.
    pub(crate) fn sync_full(fd: BorrowedFd<'_>) -> io::Result<()> {
        if rustix::fs::fcntl_fullfsync(fd).is_err() {
            rustix::fs::fsync(fd)?;
        }
        Ok(())
    }

    #[cfg(any(target_os = "ios", test, feature = "testing"))]
    pub use kqueue::{Fired, Kqueue, open_for_events};

    /// The kqueue the watcher of a root uses on iOS, which has no FSEvents
    /// (the core's `fsroot::watcher`); compiled on macOS for the tests.
    #[cfg(any(target_os = "ios", test, feature = "testing"))]
    mod kqueue {
        use rustix::buffer::spare_capacity;
        use rustix::event::kqueue::{
            Event, EventFilter, EventFlags, UserDefinedFlags, UserFlags, VnodeEvents, kevent,
            kqueue,
        };
        use rustix::fs::{Mode, OFlags};
        use rustix::io::Errno;
        use std::ffi::c_void;
        use std::io;
        use std::mem::MaybeUninit;
        use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
        use std::ptr;
        use std::time::Duration;

        /// `<sys/fcntl.h>`: a descriptor for event notifications only. It
        /// reads nothing and keeps no volume busy.
        const O_EVTONLY: u32 = 0x0000_8000;
        /// The ident of the user event `Kqueue::wake` triggers.
        const WAKE: isize = 0;
        /// At most this many events are taken in one wait.
        const EVENTS_MAX: usize = 256;

        /// What a kqueue reported.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Fired {
            /// `Kqueue::wake` was called.
            Woken,
            /// What was added with `token` changed: its content or its
            /// entries (`changed`), or it was deleted, renamed, or revoked
            /// (`gone`).
            Vnode {
                token: usize,
                changed: bool,
                gone: bool,
            },
        }

        /// A kqueue of vnode watches. Whoever adds a descriptor keeps it
        /// open until it is removed, so the kqueue never holds a closed
        /// one.
        #[derive(Debug)]
        pub struct Kqueue {
            fd: OwnedFd,
        }

        impl Kqueue {
            pub fn new() -> io::Result<Kqueue> {
                let queue = Kqueue { fd: kqueue()? };
                queue.apply(&[Event::new(
                    EventFilter::User {
                        ident: WAKE,
                        flags: UserFlags::empty(),
                        user_flags: UserDefinedFlags::new(0),
                    },
                    EventFlags::ADD | EventFlags::CLEAR,
                    ptr::null_mut(),
                )])?;
                Ok(queue)
            }

            /// Watches the object `fd` holds — a folder's entries, a file's
            /// content — and its deletion, renaming, or revocation, reported
            /// with `token`. The caller keeps `fd` open until `remove`.
            pub fn add(&self, fd: BorrowedFd<'_>, token: usize) -> io::Result<()> {
                let flags = VnodeEvents::WRITE
                    | VnodeEvents::EXTEND
                    | VnodeEvents::LINK
                    | VnodeEvents::DELETE
                    | VnodeEvents::RENAME
                    | VnodeEvents::REVOKE;
                self.apply(&[Event::new(
                    EventFilter::Vnode {
                        vnode: fd.as_raw_fd(),
                        flags,
                    },
                    EventFlags::ADD | EventFlags::CLEAR,
                    ptr::without_provenance_mut::<c_void>(token),
                )])
            }

            /// Stops watching `fd`, which the caller closes after.
            pub fn remove(&self, fd: BorrowedFd<'_>) -> io::Result<()> {
                self.apply(&[Event::new(
                    EventFilter::Vnode {
                        vnode: fd.as_raw_fd(),
                        flags: VnodeEvents::empty(),
                    },
                    EventFlags::DELETE,
                    ptr::null_mut(),
                )])
            }

            /// Ends the wait in progress, or the next one.
            pub fn wake(&self) -> io::Result<()> {
                self.apply(&[Event::new(
                    EventFilter::User {
                        ident: WAKE,
                        flags: UserFlags::TRIGGER,
                        user_flags: UserDefinedFlags::new(0),
                    },
                    EventFlags::empty(),
                    ptr::null_mut(),
                )])
            }

            /// Waits until something fires, and adds what did to `out`. A
            /// signal that interrupts the wait ends it with nothing.
            pub fn wait(&self, out: &mut Vec<Fired>) -> io::Result<()> {
                let mut events = Vec::with_capacity(EVENTS_MAX);
                // SAFETY: the change list is empty, so no descriptor is
                // added; every one the kqueue holds stays open until
                // `remove` takes it out, as `add` requires. What returns is
                // read as data: the token comes from `udata`.
                #[expect(unsafe_code)]
                let waited = unsafe { kevent(&self.fd, &[], spare_capacity(&mut events), None) };
                match waited {
                    Ok(_) => {}
                    Err(Errno::INTR) => return Ok(()),
                    Err(errno) => return Err(errno.into()),
                }
                for event in events {
                    out.push(match event.filter() {
                        EventFilter::Vnode { flags, .. } => Fired::Vnode {
                            token: event.udata().addr(),
                            changed: flags.intersects(
                                VnodeEvents::WRITE | VnodeEvents::EXTEND | VnodeEvents::LINK,
                            ),
                            gone: flags.intersects(
                                VnodeEvents::DELETE | VnodeEvents::RENAME | VnodeEvents::REVOKE,
                            ),
                        },
                        _ => Fired::Woken,
                    });
                }
                Ok(())
            }

            fn apply(&self, changes: &[Event]) -> io::Result<()> {
                let mut none: [MaybeUninit<Event>; 0] = [];
                // SAFETY: each change adds a descriptor its caller keeps
                // open while the kqueue holds it (`add`), takes one out
                // before it is closed (`remove`), or names no descriptor
                // (the user event). With no room for events, nothing is
                // waited for.
                #[expect(unsafe_code)]
                unsafe { kevent(&self.fd, changes, &mut none, Some(Duration::ZERO)) }?;
                Ok(())
            }
        }

        /// Opens the regular file `name` in the folder `dir` for event
        /// notifications only (`O_EVTONLY`), never through a symlink.
        pub fn open_for_events(dir: BorrowedFd<'_>, name: &str) -> io::Result<OwnedFd> {
            let flags = OFlags::from_bits_retain(O_EVTONLY)
                | OFlags::NONBLOCK
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC;
            Ok(rustix::fs::openat(dir, name, flags, Mode::empty())?)
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io;
    use std::os::fd::{AsRawFd, BorrowedFd};
    use std::os::unix::ffi::OsStringExt;

    /// Linux has no dataless files.
    pub(crate) fn is_not_downloaded(_errno: rustix::io::Errno) -> bool {
        false
    }

    pub(crate) fn refuse_downloads() {}

    pub(crate) fn allow_downloads() {}

    /// The absolute path the system holds for an open descriptor
    /// (`/proc/self/fd`).
    pub(crate) fn fd_path(fd: BorrowedFd<'_>) -> io::Result<Vec<u8>> {
        let link = format!("/proc/self/fd/{}", fd.as_raw_fd());
        Ok(std::fs::read_link(link)?.into_os_string().into_vec())
    }

    pub(crate) fn is_dataless(_fd: BorrowedFd<'_>) -> io::Result<bool> {
        Ok(false)
    }

    pub(crate) fn sync_ordered(fd: BorrowedFd<'_>) -> io::Result<()> {
        Ok(rustix::fs::fsync(fd)?)
    }

    pub(crate) fn sync_full(fd: BorrowedFd<'_>) -> io::Result<()> {
        Ok(rustix::fs::fsync(fd)?)
    }

    /// Whether an ACL may let anyone but the owner in beyond what the mode
    /// bits show: never on Linux. A POSIX ACL's named entries and its
    /// group are bounded by its mask, which the mode's group bits hold, and
    /// others by the mode's other bits, so a mode without group or other
    /// bits already keeps everyone but the owner out.
    pub(crate) fn has_acl(_fd: BorrowedFd<'_>) -> io::Result<bool> {
        Ok(false)
    }

    /// Nothing to remove on Linux, for the reason [`has_acl`] gives.
    pub(crate) fn strip_acl(_fd: BorrowedFd<'_>) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn a_thread_refuses_to_download_once_asked() {
        std::thread::spawn(|| {
            super::refuse_downloads();
            assert!(super::refusing_downloads());
            super::refuse_downloads();
            assert!(super::refusing_downloads());
        })
        .join()
        .unwrap();
    }

    /// An `ATTR_CMN_NAME` answer for `name`, as the kernel lays it out.
    fn answer(name: &[u8]) -> Vec<u8> {
        let mut answer = Vec::new();
        answer.extend_from_slice(
            &u32::try_from(4 + 8 + name.len() + 1)
                .unwrap_or(u32::MAX)
                .to_ne_bytes(),
        );
        answer.extend_from_slice(&8i32.to_ne_bytes());
        answer.extend_from_slice(
            &u32::try_from(name.len() + 1)
                .unwrap_or(u32::MAX)
                .to_ne_bytes(),
        );
        answer.extend_from_slice(name);
        answer.push(0);
        answer
    }

    #[test]
    fn a_name_answer_is_read_within_its_bounds() {
        assert_eq!(super::name_in(&answer(b"A.json")), Some(b"A.json".to_vec()));
        let mut long = answer(b"A.json");
        long[0..4].copy_from_slice(&1000u32.to_ne_bytes());
        assert_eq!(super::name_in(&long), None, "a length past the answer");
        let mut far = answer(b"A.json");
        far[4..8].copy_from_slice(&500i32.to_ne_bytes());
        assert_eq!(super::name_in(&far), None, "an offset past the answer");
        let mut back = answer(b"A.json");
        back[4..8].copy_from_slice(&(-8i32).to_ne_bytes());
        assert_eq!(super::name_in(&back), None, "an offset before the answer");
        let mut wide = answer(b"A.json");
        wide[8..12].copy_from_slice(&64u32.to_ne_bytes());
        assert_eq!(super::name_in(&wide), None, "a name past the answer");
        let mut open = answer(b"A.json");
        let last = open.len() - 1;
        open[last] = b'x';
        assert_eq!(super::name_in(&open), None, "no closing NUL");
        assert_eq!(super::name_in(&answer(b"")), None, "an empty name");
        assert_eq!(
            super::name_in(&[0u8; 3]),
            None,
            "too short to hold a length"
        );
    }

    #[test]
    fn the_dataless_flag_marks_a_placeholder() {
        assert!(super::dataless(0x4000_0000));
        assert!(super::dataless(0x4000_8000));
        assert!(!super::dataless(0));
        assert!(!super::dataless(0x0000_8000), "UF_HIDDEN is not dataless");
    }
}
