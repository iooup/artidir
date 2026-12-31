//! What the watched folders of one root held when last looked at, on
//! macOS. FSEvents tells a path's earlier changes with its later ones: a
//! file made moments before is told as made and written again when only
//! its mode, its owner, or an extended attribute changes, and a stream
//! may tell what changed just before it started. So a path an event names
//! is looked at: what is there is compared with what was there when its
//! folder was first watched, or when the path was last reported, and only
//! a difference is reported (`spec/events.md` §1). The flags decide for a
//! path no watched folder holds, one that cannot be looked at, and one not
//! there when last seen and not there now.
//!
//! What is taken as seen is always something every subscriber covering the
//! path was told to read after: a folder's entries when they are listed for
//! its first watch, before its subscriber's first read, or when events were
//! lost and every subscriber reads everything again; and a path when it is
//! reported, to every subscription that covers it. Being the same as then
//! says nothing was read in between only where the path held something: one
//! absent then and now may have come and gone, and been read, between. A
//! miss the spec accepts follows (`spec/events.md` §1): a file moved away
//! and back between two looks, which a carried rename cannot be told from. A
//! later watch of a folder takes nothing as seen, and another folder taking
//! a watched one's place forgets what that one held: a file moved from the
//! one to the other keeps its stamp, and a subscriber of the folder may have
//! listed the other before it came.
//!
//! A subscription's folders are listed before the watch's state is taken
//! (`Listed`), and the folders listed again when events were lost are
//! listed outside this module's own lock, which a watch takes under that
//! state: a large folder holds up no other source's events. One root
//! remembers at most `ROOT_ENTRIES_MAX` entries in all.

use super::stamp::{ENTRIES_MAX, Stamp, entries};
use super::{Event, convert};
use crate::ctx::Ctx;
use crate::fsroot::{FsError, OpenDir, Root, refuse_downloads};
use crate::refs::Rel;
use cap_std::fs::Dir;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long looking at one folder, or at one path, may take.
const LOOK_TIMEOUT: Duration = Duration::from_secs(5);
/// A date of a whole second, as a volume that keeps dates to the second,
/// or to two, writes them, is not taken as unchanged when it was looked at
/// less than this many seconds after it: a write later in the same second
/// may leave the same date and size.
const COARSE_SECS: i64 = 2;
/// At most this many entries are remembered of all the folders watched
/// under one root, about 10 MB: what a folder holds past them is not
/// known.
pub(super) const ROOT_ENTRIES_MAX: usize = 16 * ENTRIES_MAX;

/// What the folders watched under one root held.
pub(super) struct Seen {
    root: Root,
    held: Mutex<Held>,
    /// At most how many entries `held` remembers: `ROOT_ENTRIES_MAX`, or
    /// what a test says.
    room: usize,
}

/// The watched folders, by resolved rel.
#[derive(Default)]
struct Held {
    folders: HashMap<Rel, Folder>,
    /// How many entries they remember in all.
    entries: usize,
    /// The number the last folder watched anew took.
    numbered: u64,
}

struct Folder {
    /// Which first watch made it: a listing made for another is not taken.
    number: u64,
    /// How many watches of it there are.
    count: usize,
    /// Its own kind and identity, when it could be opened.
    own: Option<Stamp>,
    /// What it held that a Ref can name, by name.
    entries: BTreeMap<String, Looked>,
    /// Whether what it holds is not all known: it held more than
    /// `ENTRIES_MAX`, or more than its root had room for, or could not be
    /// listed.
    unknown: bool,
}

/// An entry as it was looked at, and when, in seconds since the epoch.
#[derive(Clone, Copy)]
struct Looked {
    stamp: Stamp,
    at: i64,
}

impl Looked {
    /// Whether its date could hide a write made in the same second.
    fn coarse(&self) -> bool {
        let (secs, nanos) = self.stamp.modified;
        self.stamp.file && nanos == 0 && secs.saturating_add(COARSE_SECS) > self.at
    }
}

/// A folder as it was listed, before a watch takes it as seen.
pub(super) struct Listed {
    /// Its resolved rel.
    rel: Rel,
    own: Option<Stamp>,
    entries: BTreeMap<String, Looked>,
    unknown: bool,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn secs(now: SystemTime) -> i64 {
    now.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn look_ctx() -> Ctx {
    Ctx::with_deadline(Instant::now() + LOOK_TIMEOUT)
}

fn own(open: &OpenDir) -> Option<Stamp> {
    open.as_dir().dir_metadata().ok().map(|m| Stamp::of(&m))
}

impl Listed {
    /// Each of the folders at `rels` under `root`, as it is now: at most
    /// `ROOT_ENTRIES_MAX` entries in all, past which what a folder holds
    /// is not known, as nothing is of one that cannot be opened. Its watch
    /// then knows none of its entries, and lists nothing under the
    /// watch's state.
    pub(super) fn folders(ctx: &Ctx, root: &Root, rels: &[Rel], now: SystemTime) -> Vec<Listed> {
        let mut left = ROOT_ENTRIES_MAX;
        rels.iter()
            .map(|rel| match root.open_dir(ctx, rel) {
                Ok(open) => {
                    let listed = Listed::of(&open, open.resolved().rel(), left, now);
                    left = left.saturating_sub(listed.entries.len());
                    listed
                }
                Err(_) => Listed::nothing(rel, None, true),
            })
            .collect()
    }

    /// What is at `rel` under `root` now, at most `max` entries of it:
    /// nothing where nothing is there.
    fn at(ctx: &Ctx, root: &Root, rel: &Rel, max: usize, now: SystemTime) -> Listed {
        match root.open_dir(ctx, rel) {
            Ok(open) => Listed::of(&open, rel, max, now),
            Err(FsError::NotFound | FsError::NotAFolder) => Listed::nothing(rel, None, false),
            Err(_) => Listed::nothing(rel, None, true),
        }
    }

    /// The folder `open`, at `rel`, as it is now, at most `max` of its
    /// entries.
    fn of(open: &OpenDir, rel: &Rel, max: usize, now: SystemTime) -> Listed {
        #[cfg(test)]
        Hold::wait(rel);
        let own = own(open);
        match entries(open.as_dir(), rel, max.min(ENTRIES_MAX)) {
            Ok((found, truncated)) => {
                let at = secs(now);
                Listed {
                    rel: rel.clone(),
                    own,
                    entries: found
                        .into_iter()
                        .map(|(name, stamp)| (name, Looked { stamp, at }))
                        .collect(),
                    unknown: truncated,
                }
            }
            Err(_) => Listed::nothing(rel, own, true),
        }
    }

    /// The folder `own`, or none, at `rel`, of which no entry is known:
    /// none is there, or none is known when `unknown`.
    fn nothing(rel: &Rel, own: Option<Stamp>, unknown: bool) -> Listed {
        Listed {
            rel: rel.clone(),
            own,
            entries: BTreeMap::new(),
            unknown,
        }
    }
}

impl Seen {
    pub(super) fn new(root: Root) -> Seen {
        Seen {
            root,
            held: Mutex::new(Held::default()),
            room: ROOT_ENTRIES_MAX,
        }
    }

    /// One whose root remembers at most `room` entries (tests).
    #[cfg(test)]
    fn with_room(root: Root, room: usize) -> Seen {
        Seen {
            room,
            ..Seen::new(root)
        }
    }

    /// One more watch of the folder `open`, at the resolved `rel`. The
    /// first takes `listed` as seen when it is this folder, as it was
    /// listed before the watch began, and knows none of its entries when
    /// it is another; with none, as a watcher started again watches each
    /// folder, it lists the folder itself. A later watch keeps what is
    /// known, which may be older than what the folder holds now, so that a
    /// change an earlier watcher has yet to hear of is still reported.
    /// It sets nothing on the subscriber's thread: the root's look-ups,
    /// which opened the folder, refuse downloads on any thread that makes
    /// them (`artidir-fs`).
    pub(super) fn watch(&self, rel: &Rel, open: &OpenDir, listed: Option<Listed>, now: SystemTime) {
        let room = {
            let mut held = locked(&self.held);
            if let Some(folder) = held.folders.get_mut(rel) {
                folder.count += 1;
                return;
            }
            self.room.saturating_sub(held.entries)
        };
        let own = own(open);
        let listed = match listed {
            Some(listed) if listed.rel == *rel && own.is_some() && listed.own == own => listed,
            Some(_) => Listed::nothing(rel, own, true),
            None => Listed::of(open, rel, room, now),
        };
        let mut held = locked(&self.held);
        let Held {
            folders,
            entries,
            numbered,
        } = &mut *held;
        if let Some(folder) = folders.get_mut(rel) {
            folder.count += 1;
            return;
        }
        *numbered += 1;
        let mut folder = Folder::empty(*numbered, 1);
        folder.take(listed, entries, self.room);
        folders.insert(rel.clone(), folder);
    }

    /// One watch fewer of the folder at the resolved `rel`; the last
    /// forgets what it held.
    pub(super) fn unwatch(&self, rel: &Rel) {
        let mut held = locked(&self.held);
        let Held {
            folders, entries, ..
        } = &mut *held;
        if let Some(folder) = folders.get_mut(rel) {
            folder.count = folder.count.saturating_sub(1);
            if folder.count == 0 {
                *entries -= folder.entries.len();
                folders.remove(rel);
            }
        }
    }

    /// An event of the watcher of the root at `base`, judged by what each
    /// path it names holds at `now` (`convert`). Lost events list every
    /// watched folder again.
    pub(super) fn report(
        &self,
        base: &[u8],
        result: notify::Result<notify::Event>,
        now: SystemTime,
    ) -> Option<Event> {
        // Looking at a path on the stream's thread never fetches it.
        refuse_downloads();
        let event = convert(base, result, &|rel| self.changed(rel, now));
        if event == Some(Event::Rescan) {
            self.relist(now);
        }
        event
    }

    /// Which of `rels` changed since they were last seen, asked with no
    /// event: one no watched folder can tell is none of them.
    pub(super) fn changed_of(&self, mut rels: Vec<Rel>, now: SystemTime) -> Vec<Rel> {
        // Looking at a path never fetches it.
        refuse_downloads();
        rels.retain(|rel| self.changed(rel, now) == Some(true));
        rels
    }

    /// Lists every watched folder again, each outside the lock: events
    /// were lost, and each of its subscribers is told to read everything
    /// again once this returns. A folder watched anew meanwhile keeps the
    /// listing its watch made.
    fn relist(&self, now: SystemTime) {
        let watched: Vec<(Rel, u64, usize)> = locked(&self.held)
            .folders
            .iter()
            .map(|(rel, folder)| (rel.clone(), folder.number, folder.entries.len()))
            .collect();
        for (rel, number, had) in watched {
            let room = self
                .room
                .saturating_sub(locked(&self.held).entries)
                .saturating_add(had);
            let listed = Listed::at(&look_ctx(), &self.root, &rel, room, now);
            let mut held = locked(&self.held);
            let Held {
                folders, entries, ..
            } = &mut *held;
            if let Some(folder) = folders.get_mut(&rel).filter(|f| f.number == number) {
                folder.take(listed, entries, self.room);
            }
        }
    }

    /// Whether what `rel` holds now differs from what was last seen there
    /// as an entry of a watched folder, taking what it holds now as seen
    /// when it does; none where its event's kind must tell: no watched
    /// folder holds it, it cannot be looked at, it was not there when last
    /// seen and is not there now, or its folder holds more than is
    /// remembered or was replaced. A watched folder itself has changed when
    /// another folder, or none, is at its rel; else it is not known: moved
    /// away and back, the same folder may hold what changed while it was
    /// away, which no event of its entries tells.
    fn changed(&self, rel: &Rel, now: SystemTime) -> Option<bool> {
        let mut held = locked(&self.held);
        let Held {
            folders, entries, ..
        } = &mut *held;
        let ctx = look_ctx();
        let room = self.room;
        let entry = match (rel.parent(), rel.name()) {
            (Some(parent), Some(name)) => folders.get_mut(&parent).and_then(|folder| {
                folder.entry_changed(&ctx, &self.root, &parent, name, entries, room, now)
            }),
            _ => None,
        };
        let Some(folder) = folders.get_mut(rel) else {
            return entry;
        };
        let replaced = folder.replaced_at(&ctx, &self.root, rel, entries);
        (replaced || entry == Some(true)).then_some(true)
    }
}

impl Folder {
    fn empty(number: u64, count: usize) -> Folder {
        Folder {
            number,
            count,
            own: None,
            entries: BTreeMap::new(),
            unknown: false,
        }
    }

    /// Takes `listed` as what it holds, keeping as many entries as its
    /// root, which remembers `remembered` of at most `room`, has room for.
    fn take(&mut self, listed: Listed, remembered: &mut usize, room: usize) {
        *remembered -= self.entries.len();
        let left = room.saturating_sub(*remembered);
        self.own = listed.own;
        self.unknown = listed.unknown || listed.entries.len() > left;
        self.entries = if listed.entries.len() > left {
            listed.entries.into_iter().take(left).collect()
        } else {
            listed.entries
        };
        *remembered += self.entries.len();
    }

    /// Whether its entry `name` changed since it was last seen, taking
    /// what is there now as seen when it did; none where its event's kind
    /// must tell: it cannot be looked at, it was not there then and is not
    /// there now, or another folder is at its rel, whose entries are not
    /// this one's, which it then forgets. A new entry is remembered while
    /// its root, which remembers `remembered` of at most `room`, has room.
    #[expect(
        clippy::too_many_arguments,
        reason = "the root's count of what it remembers lives beside the folders"
    )]
    fn entry_changed(
        &mut self,
        ctx: &Ctx,
        root: &Root,
        rel: &Rel,
        name: &str,
        remembered: &mut usize,
        room: usize,
        now: SystemTime,
    ) -> Option<bool> {
        let open = match root.open_dir(ctx, rel) {
            Ok(open) => Some(open),
            // Its folder is gone, and it with it.
            Err(FsError::NotFound | FsError::NotAFolder) => None,
            Err(_) => return None,
        };
        let mut found = match &open {
            Some(open) => {
                let own = own(open);
                if own.is_none() || own != self.own {
                    self.replaced(own, remembered);
                    return None;
                }
                match open.as_dir().symlink_metadata(name) {
                    Ok(meta) => Some(Stamp::of(&meta)),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(_) => return None,
                }
            }
            None => None,
        };
        let before = self.entries.get(name).copied();
        // Not there when last seen, and not there now: it may have come and
        // gone between, as a lock file or an atomic save's temporary file
        // does, and been read; the event's kind tells.
        if before.is_none() && (self.unknown || found.is_none()) {
            return None;
        }
        let mut same = match (before, found) {
            (Some(before), Some(stamp)) => before.stamp == stamp && !before.coarse(),
            _ => false,
        };
        // A volume that folds case, or Unicode's forms, finds an entry by
        // another spelling of its name: renamed to another spelling, it is
        // still found by the old one, as it was. Before an event is dropped,
        // the folder is asked whether it lists that spelling; an event that
        // names the old spelling later finds the entry anew, and is told.
        if same
            && found.is_some()
            && let Some(open) = &open
        {
            match spelled(ctx, open, name) {
                Some(true) => {}
                Some(false) => {
                    found = None;
                    same = false;
                }
                None => return None,
            }
        }
        if same {
            return Some(false);
        }
        match found {
            Some(stamp) if before.is_some() => {
                let at = secs(now);
                self.entries.insert(name.to_owned(), Looked { stamp, at });
            }
            Some(stamp) if self.entries.len() < ENTRIES_MAX && *remembered < room => {
                let at = secs(now);
                self.entries.insert(name.to_owned(), Looked { stamp, at });
                *remembered += 1;
            }
            Some(_) => self.unknown = true,
            None => {
                if self.entries.remove(name).is_some() {
                    *remembered -= 1;
                }
            }
        }
        Some(true)
    }

    /// Whether another folder, or none, is at its `rel` now than when it
    /// was last seen, forgetting what this one held when it is. Its date
    /// and what it holds are its entries'.
    fn replaced_at(&mut self, ctx: &Ctx, root: &Root, rel: &Rel, remembered: &mut usize) -> bool {
        let own = match root.open_dir(ctx, rel) {
            Ok(open) => own(&open),
            Err(FsError::NotFound | FsError::NotAFolder) => None,
            Err(_) => return false,
        };
        if own.is_some() && own == self.own {
            return false;
        }
        self.replaced(own, remembered);
        true
    }

    /// Another folder, `own`, or none, is at its rel: what this one held
    /// is not known to be what that one holds, and each entry is judged
    /// by its event's kind until the folder is listed again.
    fn replaced(&mut self, own: Option<Stamp>, remembered: &mut usize) {
        *remembered -= self.entries.len();
        self.own = own;
        self.entries.clear();
        self.unknown = true;
    }
}

/// Whether the folder `open` lists its entry `name` spelled exactly so;
/// none when that cannot be told. The folder is asked the name it keeps
/// (`artidir-fs`'s `spelling`), in one call whatever it holds; where it
/// cannot tell, on a volume that may give back the spelling it was asked
/// by, as exFAT, FAT, or an SMB share, or when the call fails, its names
/// are read.
fn spelled(ctx: &Ctx, open: &OpenDir, name: &str) -> Option<bool> {
    match open.spelling(ctx, name) {
        Ok(kept) => Some(kept.is_some_and(|kept| kept.as_bytes() == name.as_bytes())),
        Err(_) => listed(open.as_dir(), name),
    }
}

/// Whether the folder `dir` lists an entry spelled exactly `name`; none
/// when that cannot be told: it cannot be listed, or holds more than
/// `ENTRIES_MAX` entries before it.
fn listed(dir: &Dir, name: &str) -> Option<bool> {
    for (n, entry) in dir.entries().ok()?.enumerate() {
        if n == ENTRIES_MAX {
            return None;
        }
        if entry.ok()?.file_name().as_bytes() == name.as_bytes() {
            return Some(true);
        }
    }
    Some(false)
}

/// A listing held until the test lets it go, as long as a large folder's
/// on a slow volume (tests).
#[cfg(test)]
pub(crate) struct Hold {
    name: String,
    began: std::sync::mpsc::Sender<()>,
    go: std::sync::mpsc::Receiver<()>,
}

#[cfg(test)]
static HOLDS: Mutex<Vec<Hold>> = Mutex::new(Vec::new());

#[cfg(test)]
impl Hold {
    /// Holds the next listing of a folder named `name`: the receiver hears
    /// when it begins, and dropping the sender lets it go.
    pub(crate) fn next(name: &str) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (began, begun) = std::sync::mpsc::channel();
        let (going, go) = std::sync::mpsc::channel();
        locked(&HOLDS).push(Hold {
            name: name.to_owned(),
            began,
            go,
        });
        (begun, going)
    }

    /// Waits, at most a minute, when the listing of the folder at `rel` is
    /// held.
    fn wait(rel: &Rel) {
        let hold = {
            let mut holds = locked(&HOLDS);
            let at = holds
                .iter()
                .position(|hold| rel.name() == Some(hold.name.as_str()));
            at.map(|at| holds.swap_remove(at))
        };
        if let Some(hold) = hold {
            let _ = hold.began.send(());
            let _ = hold.go.recv_timeout(Duration::from_secs(60));
        }
    }
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
