//! Bringing the content of a file the system keeps elsewhere — an iCloud
//! Drive placeholder — to this machine, for the one file a person opened
//! (`spec/refs-and-storage.md` §3).
//!
//! Reading such a file makes the system fetch it, and the read returns
//! when the fetch ends: seconds, or never while there is no network. So it
//! runs on a thread of its own, the only one that lets a read fetch, and
//! nobody joins it: the caller waits at most `DownloadWaitSecs`, and a
//! fetch still going then goes on without it.

use crate::{Check, FsError, sys};
use artidir_base::limits::as_usize;
use cap_std::fs::File;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

/// How often a wait asks whether its request may go on.
const STEP: Duration = Duration::from_millis(50);

/// The fetches this process has going, at most `DownloadsMax`.
static GOING: AtomicUsize = AtomicUsize::new(0);

/// One of the `DownloadsMax` places, given back when its fetch ends.
struct Place;

impl Place {
    fn take() -> Option<Place> {
        GOING
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |going| {
                (going < as_usize::DOWNLOADS_MAX).then_some(going + 1)
            })
            .ok()
            .map(|_| Place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        GOING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Has the system bring the content of `file`, and waits for it, at most
/// `wait`. `NotDownloaded` when it did not come by then, could not come, or
/// `DownloadsMax` others are still going.
pub(crate) fn bring(ctx: &dyn Check, file: File, wait: Duration) -> Result<(), FsError> {
    ctx.check()?;
    let place = Place::take().ok_or(FsError::NotDownloaded)?;
    let (came, coming) = channel();
    thread::Builder::new()
        .name("artidir-download".to_owned())
        .spawn(move || {
            let _place = place;
            sys::allow_downloads();
            #[cfg(any(test, feature = "testing"))]
            away::bring(&file);
            // To its end: a provider may bring no more than what is read.
            let read = std::io::copy(&mut &file, &mut std::io::sink());
            let _ = came.send(read.is_ok());
        })?;
    let until = Instant::now() + wait;
    loop {
        ctx.check()?;
        let left = until.saturating_duration_since(Instant::now());
        match coming.recv_timeout(left.min(STEP)) {
            Ok(true) => return Ok(()),
            Err(RecvTimeoutError::Timeout) if !left.is_zero() => {}
            _ => return Err(FsError::NotDownloaded),
        }
    }
}

/// Files a test says are not on this machine: no test can make a real one,
/// since only the system may mark a file so.
#[cfg(any(test, feature = "testing"))]
pub mod away {
    use cap_std::fs::{File, MetadataExt};
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::{Mutex, PoisonError};
    use std::time::Duration;

    /// What the system does when it is asked for a file.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Asked {
        /// It brings the file.
        Comes,
        /// It says nothing until the file is here.
        Waits,
    }

    static AWAY: Mutex<BTreeMap<(u64, u64), Asked>> = Mutex::new(BTreeMap::new());

    /// The (device, inode) of the file at `path`; of no file when there is
    /// none.
    fn at(path: &Path) -> (u64, u64) {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).map_or((0, 0), |meta| (meta.dev(), meta.ino()))
    }

    fn how(identity: (u64, u64)) -> Option<Asked> {
        AWAY.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&identity)
            .copied()
    }

    /// Says the file at `path` is not here.
    pub fn send(path: &Path, asked: Asked) {
        AWAY.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(at(path), asked);
    }

    /// Whether the file at `path` is not here.
    pub fn is(path: &Path) -> bool {
        how(at(path)).is_some()
    }

    /// The file at `path` is here again.
    pub fn arrive(path: &Path) {
        gone(at(path));
    }

    fn gone(identity: (u64, u64)) {
        AWAY.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&identity);
    }

    pub(crate) fn holds(identity: (u64, u64)) -> bool {
        how(identity).is_some()
    }

    /// What the read of a file that is not here does.
    pub(super) fn bring(file: &File) {
        let Ok(meta) = file.metadata() else { return };
        let identity = (meta.dev(), meta.ino());
        while how(identity) == Some(Asked::Waits) {
            std::thread::sleep(Duration::from_millis(1));
        }
        gone(identity);
    }
}
