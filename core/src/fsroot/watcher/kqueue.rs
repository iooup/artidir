//! The watcher of one root on iOS, which has no FSEvents: a kqueue of the
//! core's own (`spec/events.md` §1). kqueue says that a folder's entries
//! changed, never which, so a folder that fires is listed again and
//! compared with what was last seen in it: each entry added, removed, or
//! whose identity, size, or date changed is reported. A write in place
//! changes no folder: a file's own vnode reports it, and the files of the
//! watched folders get one while the vnodes stay within half the
//! descriptors the process may open. A folder deleted or moved away is
//! reported itself, and what its rel names then, if anything, is watched in
//! its place; otherwise it is watched again when a subscription asks for it
//! once more. A folder asked for again is listed and compared at once, so a
//! change no vnode reported shows then (`spec/events.md` §5). Compiled on
//! macOS for its tests.

use super::stamp::{ENTRIES_MAX, Stamp, entries};
use super::{Event, Look};
use crate::ctx::Ctx;
use crate::fsroot::{Fired, FsError, Kqueue, OpenDir, Root, open_for_events, refuse_downloads};
use crate::refs::Rel;
use cap_std::fs::File;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

/// At most this many vnodes, however many descriptors the process may
/// open.
const VNODES_MAX: usize = 4096;

/// The watcher of one root: a kqueue, and a thread that waits on it and
/// reports to the sink. Dropping it stops the thread and waits for it.
pub(crate) struct KqueueWatcher {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    queue: Kqueue,
    /// The root, to open again what a folder's rel names after it moved.
    root: Root,
    stop: AtomicBool,
    state: Mutex<State>,
}

struct State {
    /// Each folder watched, by resolved rel.
    folders: HashMap<Rel, Folder>,
    vnodes: Vnodes,
    /// Folders to list again and compare, on the thread.
    again: BTreeSet<Rel>,
}

/// The vnodes the kqueue holds, by token.
struct Vnodes {
    tokens: HashMap<usize, Watched>,
    next: usize,
    /// How many descriptors they hold.
    held: usize,
    /// A file gets a vnode only while fewer than this many are held.
    budget: usize,
}

/// What a token watches.
#[derive(Debug, Clone)]
enum Watched {
    Folder(Rel),
    /// A file: its folder, and its name there.
    File(Rel, String),
}

struct Folder {
    /// The folder held open for its vnode; none once it is gone.
    open: Option<OpenDir>,
    token: usize,
    /// How many subscriptions watch it.
    count: usize,
    /// What it held when last listed, by name.
    entries: BTreeMap<String, Stamp>,
    /// Whether it held more than `ENTRIES_MAX`.
    truncated: bool,
    /// Its files held open for their vnodes, by name.
    files: HashMap<String, Vnode>,
}

/// A file held open for its vnode.
struct Vnode {
    file: File,
    token: usize,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl KqueueWatcher {
    /// Starts watching the root, reporting to `sink` from the watcher's
    /// own thread. The root is watched folder by folder (`watch_folder`).
    pub(crate) fn start(
        root: &Root,
        sink: impl Fn(Event) + Send + 'static,
    ) -> Result<KqueueWatcher, FsError> {
        KqueueWatcher::with_budget(root, budget(), sink)
    }

    fn with_budget(
        root: &Root,
        budget: usize,
        sink: impl Fn(Event) + Send + 'static,
    ) -> Result<KqueueWatcher, FsError> {
        let shared = Arc::new(Shared {
            queue: Kqueue::new()?,
            root: root.try_clone()?,
            stop: AtomicBool::new(false),
            state: Mutex::new(State {
                folders: HashMap::new(),
                vnodes: Vnodes {
                    tokens: HashMap::new(),
                    next: 1,
                    held: 0,
                    budget,
                },
                again: BTreeSet::new(),
            }),
        });
        let running = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("artidir-kqueue".to_owned())
            .spawn(move || running.run(&sink))
            .map_err(FsError::from)?;
        Ok(KqueueWatcher {
            shared,
            thread: Some(thread),
        })
    }

    /// Watches the folder at `rel`, not recursively, and returns its
    /// resolved rel, which `unwatch_folder` takes. A folder already
    /// watched is listed again and compared; one that is gone, or that
    /// another took the place of, is watched as it is now. The kqueue
    /// lists the folder itself: `look` is nothing here.
    pub(crate) fn watch_folder(
        &mut self,
        ctx: &Ctx,
        root: &Root,
        rel: &Rel,
        _look: Look,
    ) -> Result<Rel, FsError> {
        let open = root.open_dir(ctx, rel)?;
        let resolved = open.resolved().rel().clone();
        let queue = &self.shared.queue;
        let mut state = locked(&self.shared.state);
        let State {
            folders,
            vnodes,
            again,
        } = &mut *state;
        if let Some(folder) = folders.get_mut(&resolved) {
            let same = folder
                .open
                .as_ref()
                .is_some_and(|held| held.identity() == open.identity());
            if !same {
                folder.retire(queue, vnodes);
                folder.attach(queue, vnodes, &resolved, open)?;
            }
            folder.count += 1;
            again.insert(resolved.clone());
            drop(state);
            queue.wake()?;
            return Ok(resolved);
        }
        let mut folder = Folder {
            open: None,
            token: 0,
            count: 1,
            entries: BTreeMap::new(),
            truncated: false,
            files: HashMap::new(),
        };
        folder.attach(queue, vnodes, &resolved, open)?;
        if let Err(error) = folder.list(queue, vnodes, &resolved) {
            folder.retire(queue, vnodes);
            return Err(error.into());
        }
        folders.insert(resolved.clone(), folder);
        Ok(resolved)
    }

    /// Stops one watch of the folder `watch_folder` returned.
    pub(crate) fn unwatch_folder(&mut self, resolved: &Rel) {
        let queue = &self.shared.queue;
        let mut state = locked(&self.shared.state);
        let State {
            folders, vnodes, ..
        } = &mut *state;
        let Some(folder) = folders.get_mut(resolved) else {
            return;
        };
        folder.count = folder.count.saturating_sub(1);
        if folder.count == 0 {
            folder.retire(queue, vnodes);
            folders.remove(resolved);
        }
    }
}

impl Drop for KqueueWatcher {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = self.shared.queue.wake();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let queue = &self.shared.queue;
        let mut state = locked(&self.shared.state);
        let State {
            folders, vnodes, ..
        } = &mut *state;
        for folder in folders.values_mut() {
            folder.retire(queue, vnodes);
        }
        folders.clear();
    }
}

impl Shared {
    fn run(&self, sink: &impl Fn(Event)) {
        // Listing and opening a dataless file must not download it.
        refuse_downloads();
        let mut fired = Vec::new();
        loop {
            fired.clear();
            let waited = self.queue.wait(&mut fired);
            if self.stop.load(Ordering::SeqCst) {
                return;
            }
            if let Err(error) = waited {
                sink(Event::Failed(error.to_string()));
                return;
            }
            let changed = locked(&self.state).handle(&self.queue, &self.root, &fired);
            if !changed.is_empty() {
                sink(Event::Changed(changed));
            }
        }
    }
}

impl State {
    /// What fired: the rels that changed, sorted.
    fn handle(&mut self, queue: &Kqueue, root: &Root, fired: &[Fired]) -> Vec<Rel> {
        let mut again = std::mem::take(&mut self.again);
        let mut changed = BTreeSet::new();
        for fired in fired {
            let Fired::Vnode {
                token,
                changed: wrote,
                gone,
            } = *fired
            else {
                continue;
            };
            // A token let go of meanwhile is not taken again.
            match self.vnodes.tokens.get(&token).cloned() {
                Some(Watched::Folder(rel)) if gone => {
                    // Deleted, moved, or revoked: reported itself. What its
                    // rel names now is watched in its place — the same
                    // folder, when the root itself moved — or, when nothing
                    // is there, once a subscription asks for it again.
                    if let Some(folder) = self.folders.get_mut(&rel) {
                        match root.open_dir(&Ctx::background(), &rel) {
                            Ok(open)
                                if folder
                                    .open
                                    .as_ref()
                                    .is_some_and(|held| held.identity() == open.identity()) =>
                            {
                                again.insert(rel.clone());
                            }
                            Ok(open) => {
                                folder.retire(queue, &mut self.vnodes);
                                if folder.attach(queue, &mut self.vnodes, &rel, open).is_ok() {
                                    again.insert(rel.clone());
                                }
                            }
                            Err(_) => {
                                folder.retire(queue, &mut self.vnodes);
                                again.remove(&rel);
                            }
                        }
                    }
                    changed.insert(rel);
                }
                Some(Watched::Folder(rel)) if wrote => {
                    again.insert(rel);
                }
                Some(Watched::File(rel, _)) if gone => {
                    // Removed, or replaced by a rename: its folder says
                    // which.
                    again.insert(rel);
                }
                Some(Watched::File(rel, name)) if wrote => {
                    if let Some(folder) = self.folders.get_mut(&rel)
                        && folder.written(&name)
                        && let Ok(file) = rel.join(&name)
                    {
                        changed.insert(file);
                    }
                }
                _ => {}
            }
        }
        for rel in again {
            if let Some(folder) = self.folders.get_mut(&rel) {
                changed.extend(folder.compare(queue, &mut self.vnodes, &rel));
            }
        }
        changed.into_iter().collect()
    }
}

impl Folder {
    /// Holds `open` for the folder at `rel`, and watches its entries; what
    /// it holds is compared with `entries` when it is next listed.
    fn attach(
        &mut self,
        queue: &Kqueue,
        vnodes: &mut Vnodes,
        rel: &Rel,
        open: OpenDir,
    ) -> Result<(), FsError> {
        let token = vnodes.add(queue, open.as_dir().as_fd(), Watched::Folder(rel.clone()))?;
        self.open = Some(open);
        self.token = token;
        Ok(())
    }

    /// Lets go of the folder's vnode and its files', and of what it held
    /// open; what it held is kept, to compare with what may come back.
    fn retire(&mut self, queue: &Kqueue, vnodes: &mut Vnodes) {
        for (_, vnode) in self.files.drain() {
            vnodes.remove(queue, vnode.file.as_fd(), vnode.token);
        }
        if let Some(open) = self.open.take() {
            vnodes.remove(queue, open.as_dir().as_fd(), self.token);
        }
    }

    /// Takes what the folder holds now as what it held, with no report,
    /// and gives its files vnodes: when it is first watched.
    fn list(&mut self, queue: &Kqueue, vnodes: &mut Vnodes, rel: &Rel) -> io::Result<()> {
        let Some(open) = &self.open else {
            return Ok(());
        };
        (self.entries, self.truncated) = entries(open.as_dir(), rel, ENTRIES_MAX)?;
        self.watch_files(queue, vnodes, rel);
        Ok(())
    }

    /// Lists the folder again and returns what changed since it was last
    /// listed: each entry added, removed, or changed, or the folder itself
    /// when it cannot be listed or holds too many to tell.
    fn compare(&mut self, queue: &Kqueue, vnodes: &mut Vnodes, rel: &Rel) -> Vec<Rel> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let Ok((now, truncated)) = entries(open.as_dir(), rel, ENTRIES_MAX) else {
            return vec![rel.clone()];
        };
        let mut changed: Vec<&str> = now
            .iter()
            .filter(|(name, stamp)| self.entries.get(*name) != Some(stamp))
            .map(|(name, _)| name.as_str())
            .collect();
        changed.extend(
            self.entries
                .keys()
                .filter(|name| !now.contains_key(*name))
                .map(String::as_str),
        );
        let mut rels: Vec<Rel> = changed
            .into_iter()
            .filter_map(|name| rel.join(name).ok())
            .collect();
        if truncated || self.truncated {
            rels.push(rel.clone());
        }
        // A file another took the place of, or that is gone, lets go of its
        // vnode; the files left without one get one, as the budget allows.
        let stale: Vec<String> = self
            .files
            .iter()
            .filter(|(name, vnode)| {
                now.get(*name).is_none_or(|stamp| {
                    vnode
                        .file
                        .metadata()
                        .is_ok_and(|held| Stamp::of(&held).ino != stamp.ino)
                })
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in stale {
            if let Some(vnode) = self.files.remove(&name) {
                vnodes.remove(queue, vnode.file.as_fd(), vnode.token);
            }
        }
        self.entries = now;
        self.truncated = truncated;
        for name in self.watch_files(queue, vnodes, rel) {
            if let Ok(file) = rel.join(&name) {
                rels.push(file);
            }
        }
        rels.sort_unstable();
        rels.dedup();
        rels
    }

    /// Gives each file of the folder without a vnode one, while the budget
    /// allows. A file that changed between the listing and its vnode is
    /// stamped as it is and named in the answer.
    fn watch_files(&mut self, queue: &Kqueue, vnodes: &mut Vnodes, rel: &Rel) -> Vec<String> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let mut moved = Vec::new();
        for (name, stamp) in &mut self.entries {
            if !stamp.file || self.files.contains_key(name) {
                continue;
            }
            if vnodes.held >= vnodes.budget {
                break;
            }
            let Ok(file) = open_for_events(open.as_dir().as_fd(), name).map(File::from) else {
                continue;
            };
            let Ok(held) = file.metadata() else {
                continue;
            };
            let Ok(token) = vnodes.add(
                queue,
                file.as_fd(),
                Watched::File(rel.clone(), name.clone()),
            ) else {
                continue;
            };
            let now = Stamp::of(&held);
            if now != *stamp {
                *stamp = now;
                moved.push(name.clone());
            }
            self.files.insert(name.clone(), Vnode { file, token });
        }
        moved
    }

    /// The file `name`'s vnode said it was written: whether what it holds
    /// changed since it was last seen.
    fn written(&mut self, name: &str) -> bool {
        let (Some(vnode), Some(stamp)) = (self.files.get(name), self.entries.get_mut(name)) else {
            return false;
        };
        let Ok(held) = vnode.file.metadata() else {
            return false;
        };
        let now = Stamp::of(&held);
        if now == *stamp {
            return false;
        }
        *stamp = now;
        true
    }
}

impl Vnodes {
    /// Watches `fd` for `watched`: its token.
    fn add(
        &mut self,
        queue: &Kqueue,
        fd: std::os::fd::BorrowedFd<'_>,
        watched: Watched,
    ) -> Result<usize, FsError> {
        let token = self.next;
        queue.add(fd, token)?;
        self.next += 1;
        self.held += 1;
        self.tokens.insert(token, watched);
        Ok(token)
    }

    /// Stops watching `fd`, before it is closed. A vnode the system revoked
    /// is gone from the kqueue already.
    fn remove(&mut self, queue: &Kqueue, fd: std::os::fd::BorrowedFd<'_>, token: usize) {
        let _ = queue.remove(fd);
        if self.tokens.remove(&token).is_some() {
            self.held = self.held.saturating_sub(1);
        }
    }
}

/// Half the descriptors the process may open, at most `VNODES_MAX`: the
/// rest stay for reading and writing.
fn budget() -> usize {
    let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile).current;
    limit
        .and_then(|n| usize::try_from(n / 2).ok())
        .unwrap_or(VNODES_MAX)
        .min(VNODES_MAX)
}

#[cfg(test)]
mod tests;
