//! `core/watch` (`spec/events.md`): subscriptions to exact files and single
//! folders, served by each source's watcher (`fsroot::watcher`: one FSEvents
//! stream per source on macOS, inotify per folder on Linux) and coalesced
//! per subscription for `WatchCoalesceMs` into invalidations, each with the
//! subscription's next generation. The same events drop the source's search
//! snapshot. Events are invalidations: they tell a consumer to re-read.
//!
//! One worker thread coalesces for every subscription; it starts with the
//! first subscription and is joined when the `Watch` is dropped.
//!
//! A root's watcher that fails is started again, at most
//! `WatchRecoveryAttempts` times; its subscribers get a `rescan`. After that
//! the source stays unwatched and health says so, until a new subscription
//! on it asks again (`spec/events.md` §5). Nothing retries on a timer.
//!
//! The core's own writes are recorded by resolved path before their change
//! is made: the store announces each write under the lock of its folder,
//! right before the rename or the unlink, and settles it once the write has
//! succeeded or withdraws it (`Watch::expect`). A window that closes while
//! it names a path with a write under way waits for that write to end, at
//! most `HOLD_MAX` past its close. Then each recorded path it names is
//! read: if its digest is what the last write that succeeded there left,
//! the change is `self` for other subscribers and not sent to the writer at
//! all; otherwise it is `external` (`spec/events.md` §3). A change is
//! judged once its write has ended, if that is within `WatchSelfWaitMs` of
//! the window's close, and only a success is the core's own. A write takes
//! only the records' lock and the worker's input, never the watch's state,
//! which is held while watchers start and stop. A subscription looks at
//! its folders before it takes the state (`fsroot::watcher::look`), so a
//! large folder holds up no other source's events.

use crate::ctx::Ctx;
use crate::fsroot::watcher::{Event, Look, RECURSIVE, RootWatcher, look};
use crate::fsroot::{FsError, Kind, Root};
use crate::limits::as_usize;
use crate::limits::{
    QUERY_CHANGED_MIN_MS, WATCH_COALESCE_MS, WATCH_RECOVERY_ATTEMPTS, WATCH_SELF_RECORD_MS,
    WATCH_SELF_WAIT_MS,
};
use crate::policy::Principal;
use crate::refs::{Ref, Rel, SourceId};
use crate::store::{self, Revision, StoreError};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// At most this many Refs name what changed in one invalidation of a
/// folder; past it, the folder alone does.
const REFS_MAX: usize = 256;
/// How long a write of the core's own is recognized in the events, from
/// the moment it succeeded (`WatchSelfRecordMs`).
const WRITE_TTL: Duration = Duration::from_millis(WATCH_SELF_RECORD_MS);
/// At most this many paths keep writes; past it, the oldest successes go
/// first, down to three quarters of it, never a write under way.
const WRITES_MAX: usize = 4096;
/// How long past its close a window waits for the core's writes under way
/// to the paths it names; a path still being written then is `external`
/// (`WatchSelfWaitMs`).
const HOLD_MAX: Duration = Duration::from_millis(WATCH_SELF_WAIT_MS);
/// How long reading one written file's digest may take.
const DIGEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the files of a [`Target::Held`] are looked at where the
/// system tells a write only once its program closes the file.
const HELD_EVERY: Duration = Duration::from_millis(QUERY_CHANGED_MIN_MS);

/// What a subscription watches (`spec/events.md` §1).
#[derive(Debug, Clone)]
pub(crate) enum Target {
    /// Exact files, which need not exist yet; their folders must.
    Files(Vec<Ref>),
    /// Exact files a program may keep open as it writes them: a database
    /// and its log.
    Held(Vec<Ref>),
    /// One folder, not recursively: its entries and itself.
    Folder(Ref),
}

/// Why an invalidation was sent (`spec/api.md` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reason {
    /// The core's own write (`self`).
    Own,
    /// A change the core did not make.
    External,
    /// Events may have been lost; re-read everything.
    Rescan,
}

impl Reason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Reason::Own => "self",
            Reason::External => "external",
            Reason::Rescan => "rescan",
        }
    }
}

/// One `watch.invalidated`, addressed to the subscription's owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalidation {
    pub(crate) owner: Principal,
    pub(crate) subscription: String,
    pub(crate) generation: u64,
    /// What changed, as the subscription named it, sorted.
    pub(crate) refs: Vec<Ref>,
    pub(crate) reason: Reason,
}

/// The watcher's state (`watch.health`, `spec/events.md` §5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum HealthState {
    #[default]
    Running,
    /// Some subscriptions are not watched.
    Degraded,
    /// No subscription is watched.
    Failed,
}

impl HealthState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            HealthState::Running => "running",
            HealthState::Degraded => "degraded",
            HealthState::Failed => "failed",
        }
    }
}

/// One `watch.health`: sent when the state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Health {
    pub(crate) state: HealthState,
    /// Which sources or subscriptions are not watched; no native path.
    pub(crate) detail: Option<String>,
}

/// What the watch hands its consumer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Notice {
    Invalidated(Invalidation),
    /// The health, and the principals holding subscriptions when it
    /// changed.
    Health(Health, Vec<Principal>),
}

/// Why a subscription was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WatchError {
    /// `WatchMaxPaths` would be passed (`watch_limit`).
    Limit,
    /// What a target resolves to is outside what the caller may watch.
    Forbidden(Ref),
    /// A target cannot be watched.
    Fs(FsError),
}

impl From<FsError> for WatchError {
    fn from(error: FsError) -> WatchError {
        WatchError::Fs(error)
    }
}

type Deliver = Arc<dyn Fn(Notice) + Send + Sync>;
type Touched = Arc<dyn Fn(&SourceId, Touch<'_>) + Send + Sync>;

/// What the watch learned of a source's files, whoever subscribes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Touch<'a> {
    /// Its watch began: what changed before is not known.
    Began,
    /// These rels may have changed, as an [`Event::Changed`] names them.
    Changed(&'a [Rel]),
    /// These rels hold what the watch last saw there ([`Event::Same`]),
    /// which another may not have seen.
    Same(&'a [Rel]),
    /// Events were lost: anything may have changed.
    Lost,
}

/// Every subscription of one core.
pub(crate) struct Watch {
    shared: Arc<Shared>,
    worker: Mutex<Option<Worker>>,
}

struct Worker {
    input: Sender<Input>,
    thread: JoinHandle<()>,
}

enum Input {
    /// The watcher of the root with this key started.
    Began(usize),
    /// An event of the watcher of one root, by the root's key.
    Event(usize, Event),
    /// A window opened outside the worker: look at the deadlines again.
    Wake,
    Stop,
}

/// Locks are taken in one order: `state` before `writes`, and `input` and
/// `held` last, with nothing taken under them. `state` is held while a
/// watcher starts, recovers, or stops; `writes` is never held across I/O
/// or while a watcher stops, and a write of the core's, under the lock of
/// its folder, takes it and `input` alone.
struct Shared {
    state: Mutex<State>,
    deliver: Deliver,
    touched: Touched,
    window: Duration,
    max_paths: usize,
    /// Whether the worker runs; it clears this as it ends.
    alive: Arc<AtomicBool>,
    /// The core's writes, and the roots with a watcher.
    writes: Mutex<Kept>,
    /// The number the last write recorded took.
    numbered: AtomicU64,
    /// How long a window waits for writes under way: `HOLD_MAX`, or what
    /// a test says.
    hold: Duration,
    /// Whether roots get the system's watchers; tests feed events by hand.
    system: bool,
    /// The worker's input, for the watchers the worker starts again.
    input: Mutex<Option<Sender<Input>>>,
    /// Starts to fail on purpose, and starts made (tests).
    #[cfg(test)]
    fail_starts: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    starts: std::sync::atomic::AtomicUsize,
    /// Told each time a closed window waits for a write (tests).
    #[cfg(test)]
    held: Mutex<Option<Sender<()>>>,
}

/// The core's writes by root and resolved rel — those under way, and recent
/// successes on roots with a watcher — and the roots with a watcher, which
/// `state.roots` holds too, so that a write never takes `state`.
#[derive(Default)]
struct Kept {
    paths: HashMap<(usize, Rel), Writes>,
    watched: HashSet<usize>,
    /// When successes past their time were last dropped from every path.
    pruned: Option<Instant>,
}

impl Kept {
    /// Changes what is kept of the core's writes to `path` with `change`,
    /// told whether its root has a watcher, and drops a success there past
    /// its time first. A path left with nothing is forgotten.
    fn change(&mut self, path: (usize, Rel), now: Instant, change: impl FnOnce(&mut Writes, bool)) {
        let watched = self.watched.contains(&path.0);
        let writes = self.paths.entry(path.clone()).or_default();
        writes.expire(now);
        change(writes, watched);
        if writes.is_empty() {
            self.paths.remove(&path);
        }
        self.bound(now);
    }

    /// Drops successes past their time from every path, once per
    /// `WRITE_TTL` or when past `WRITES_MAX` paths; then, still past it,
    /// the oldest successes with no write under way, down to three quarters
    /// of it, so that the next ones cost nothing until it is passed again.
    fn bound(&mut self, now: Instant) {
        let due = self
            .pruned
            .is_none_or(|at| now.saturating_duration_since(at) >= WRITE_TTL);
        if !due && self.paths.len() <= WRITES_MAX {
            return;
        }
        self.paths.retain(|_, w| {
            w.expire(now);
            !w.is_empty()
        });
        self.pruned = Some(now);
        if self.paths.len() <= WRITES_MAX {
            return;
        }
        let mut oldest: Vec<(Instant, &(usize, Rel))> = self
            .paths
            .iter()
            .filter(|(_, w)| w.making.is_none())
            .filter_map(|(path, w)| w.done.as_ref().map(|d| (d.at, path)))
            .collect();
        let excess = (self.paths.len() - WRITES_MAX * 3 / 4).min(oldest.len());
        if excess == 0 {
            return;
        }
        oldest.select_nth_unstable_by_key(excess - 1, |(at, _)| *at);
        let gone: Vec<(usize, Rel)> = oldest[..excess]
            .iter()
            .map(|(_, path)| (*path).clone())
            .collect();
        for path in gone {
            self.paths.remove(&path);
        }
    }
}

/// The core's own writes to one path: the last that succeeded, and the one
/// under way — announced by the store before its change, and not yet
/// settled or withdrawn. The lock of the path's folder serializes the
/// core's writes to it, so one at most is under way. Only a success is
/// matched; a write under way makes a window that names the path wait.
#[derive(Default)]
struct Writes {
    done: Option<Recorded>,
    making: Option<Recorded>,
}

impl Writes {
    /// The last success, unless it is older than `WRITE_TTL`.
    fn live(&self, now: Instant) -> Option<&Recorded> {
        self.done
            .as_ref()
            .filter(|w| now.saturating_duration_since(w.at) < WRITE_TTL)
    }

    /// Drops the last success if it is older than `WRITE_TTL`.
    fn expire(&mut self, now: Instant) {
        if self.live(now).is_none() {
            self.done = None;
        }
    }

    fn is_empty(&self) -> bool {
        self.done.is_none() && self.making.is_none()
    }
}

/// One write of the core's own: what it leaves, none for a delete.
#[derive(Clone)]
struct Recorded {
    /// Tells this write from every other the watch recorded.
    number: u64,
    revision: Option<Revision>,
    writer: Principal,
    /// When it succeeded; while it is under way, when it was announced.
    at: Instant,
}

#[derive(Default)]
struct State {
    subscriptions: BTreeMap<u64, Subscription>,
    next: u64,
    /// The watcher of each root in use, by the root's address.
    roots: HashMap<usize, Watched>,
    paths: usize,
    /// When the files of a [`Target::Held`] were last looked at.
    looked: Option<Instant>,
    /// The health last reported.
    health: HealthState,
}

struct Watched {
    root: Arc<Root>,
    /// None where events are fed by hand (tests), or once it failed.
    watcher: Option<RootWatcher>,
    /// Restarts since the last explicit request.
    attempts: u64,
    /// Whether restarts ran out: the root is not watched.
    failed: bool,
    /// Whether its source left the table: it stops with its last
    /// subscription.
    retired: bool,
}

struct Subscription {
    owner: Principal,
    root: usize,
    covers: Vec<Cover>,
    /// The folders watched on this subscription's behalf, resolved.
    folders: Vec<Rel>,
    /// Whether a program may keep its files open ([`Target::Held`]).
    held: bool,
    paths: usize,
    generation: u64,
    pending: Option<Pending>,
    /// Whether one of its folders could not be watched again.
    failed: bool,
}

/// One thing a subscription covers: the resolved rel events name, and the
/// Ref the subscription named it by.
struct Cover {
    resolved: Rel,
    named: Ref,
    folder: bool,
}

struct Pending {
    since: Instant,
    /// What changed: each Ref as named, and the resolved rel events named.
    refs: BTreeMap<String, (Ref, Rel)>,
    reason: Reason,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(root: &Arc<Root>) -> usize {
    Arc::as_ptr(root) as usize
}

impl Watch {
    /// A watch that hands invalidations to `deliver` and tells `touched` of
    /// each source whose files changed, or whose watch began, both from its
    /// worker thread.
    pub(crate) fn new(
        deliver: impl Fn(Notice) + Send + Sync + 'static,
        touched: impl Fn(&SourceId, Touch<'_>) + Send + Sync + 'static,
    ) -> Watch {
        Watch::with_limits(
            deliver,
            touched,
            Duration::from_millis(WATCH_COALESCE_MS),
            as_usize::WATCH_MAX_PATHS,
        )
    }

    pub(crate) fn with_limits(
        deliver: impl Fn(Notice) + Send + Sync + 'static,
        touched: impl Fn(&SourceId, Touch<'_>) + Send + Sync + 'static,
        window: Duration,
        max_paths: usize,
    ) -> Watch {
        Watch::build(
            Arc::new(deliver),
            Arc::new(touched),
            window,
            max_paths,
            true,
        )
    }

    fn build(
        deliver: Deliver,
        touched: Touched,
        window: Duration,
        max_paths: usize,
        system: bool,
    ) -> Watch {
        Watch {
            shared: Arc::new(Shared {
                state: Mutex::new(State::default()),
                deliver,
                touched,
                window,
                max_paths,
                alive: Arc::new(AtomicBool::new(false)),
                writes: Mutex::new(Kept::default()),
                numbered: AtomicU64::new(0),
                hold: HOLD_MAX,
                system,
                input: Mutex::new(None),
                #[cfg(test)]
                fail_starts: std::sync::atomic::AtomicUsize::new(0),
                #[cfg(test)]
                starts: std::sync::atomic::AtomicUsize::new(0),
                #[cfg(test)]
                held: Mutex::new(None),
            }),
            worker: Mutex::new(None),
        }
    }

    /// A watch whose events a test feeds by hand, with no system watcher
    /// and no worker.
    #[cfg(test)]
    pub(crate) fn by_hand(window: Duration, max_paths: usize) -> Watch {
        Watch::build(
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            window,
            max_paths,
            false,
        )
    }

    /// A watch whose events a test feeds, with a worker that closes its
    /// windows, and whose windows wait `hold` for a write under way.
    #[cfg(test)]
    fn fed(
        deliver: impl Fn(Notice) + Send + Sync + 'static,
        window: Duration,
        hold: Duration,
    ) -> Watch {
        let mut watch = Watch::build(Arc::new(deliver), Arc::new(|_, _| {}), window, 16, false);
        if let Some(shared) = Arc::get_mut(&mut watch.shared) {
            shared.hold = hold;
        }
        let _ = watch.input();
        watch
    }

    /// What closes this watch's windows when a test says.
    #[cfg(test)]
    pub(crate) fn seer(&self) -> Seer {
        Seer(Arc::clone(&self.shared))
    }

    /// The worker's input, starting the worker on first use.
    fn input(&self) -> Result<Sender<Input>, FsError> {
        let mut worker = locked(&self.worker);
        if let Some(worker) = worker.as_ref() {
            return Ok(worker.input.clone());
        }
        let (input, received) = mpsc::channel();
        let shared = Arc::clone(&self.shared);
        shared.alive.store(true, Ordering::SeqCst);
        let thread = std::thread::Builder::new()
            .name("artidir-watch".to_owned())
            .spawn(move || {
                shared.run(&received);
                shared.alive.store(false, Ordering::SeqCst);
            })
            .map_err(FsError::from)?;
        *worker = Some(Worker {
            input: input.clone(),
            thread,
        });
        *locked(&self.shared.input) = Some(input.clone());
        Ok(input)
    }

    /// The watcher of `root`, started when none runs yet. A root whose
    /// restarts ran out is started again when `retry`, with its restarts
    /// counted afresh; the answer says whether that happened.
    fn watched(&self, state: &mut State, root: &Arc<Root>, retry: bool) -> Result<bool, FsError> {
        if self.shared.system {
            self.input()?;
        }
        let at = key(root);
        match state.roots.entry(at) {
            Entry::Occupied(watched) => {
                let watched = watched.into_mut();
                if !(retry && watched.failed) {
                    return Ok(false);
                }
                watched.watcher = self.shared.start(root, at)?;
                watched.failed = false;
                watched.attempts = 0;
                self.shared.began(at);
                Ok(true)
            }
            Entry::Vacant(vacant) => {
                // Watched before its watcher starts, so that a write that
                // succeeds as it starts is kept for the changes it reports.
                locked(&self.shared.writes).watched.insert(at);
                let watcher = match self.shared.start(root, at) {
                    Ok(watcher) => watcher,
                    Err(e) => {
                        locked(&self.shared.writes).watched.remove(&at);
                        return Err(e);
                    }
                };
                vacant.insert(Watched {
                    root: Arc::clone(root),
                    watcher,
                    attempts: 0,
                    failed: false,
                    retired: false,
                });
                self.shared.began(at);
                Ok(false)
            }
        }
    }

    /// Hands notices to the consumer, outside every lock.
    fn tell(&self, notices: impl IntoIterator<Item = Notice>) {
        for notice in notices {
            (self.shared.deliver)(notice);
        }
    }

    /// Keeps the source at `root` watched so that its search snapshot is
    /// dropped as its files change: on macOS the root's stream covers it
    /// all; on Linux there is no such stream and snapshots age instead.
    pub(crate) fn follow(&self, root: &Arc<Root>) -> Result<(), FsError> {
        if !crate::fsroot::watcher::RECURSIVE {
            return Ok(());
        }
        let mut state = locked(&self.shared.state);
        self.watched(&mut state, root, false).map(|_| ())
    }

    /// Subscribes `owner` to `target` in the source at `root`: the
    /// subscription's id and its generation, 0.
    pub(crate) fn subscribe(
        &self,
        ctx: &Ctx,
        owner: &Principal,
        root: &Arc<Root>,
        target: &Target,
        allow: &dyn Fn(&Ref) -> bool,
    ) -> Result<(String, u64), WatchError> {
        let (covers, folders) = resolve(ctx, root, target)?;
        // What each target resolves to, through in-root links, must be
        // the caller's to watch too.
        for cover in &covers {
            let resolved = Ref::new(root.source().clone(), cover.resolved.clone());
            if !allow(&resolved) {
                return Err(WatchError::Forbidden(cover.named.clone()));
            }
        }
        // Each folder is looked at before the state is taken, so that a
        // large one holds up no other source's events.
        let looks = look(ctx, root, &folders);
        let paths = covers.len();
        let mut guard = locked(&self.shared.state);
        let state = &mut *guard;
        if state.paths.saturating_add(paths) > self.shared.max_paths {
            return Err(WatchError::Limit);
        }
        let at = key(root);
        if self.watched(state, root, true)? {
            // Asked again after the restarts ran out: what the others
            // watch may have changed meanwhile.
            state.rewatch(ctx, at);
            state.rescan(at, Instant::now());
            if let Some(input) = locked(&self.shared.input).as_ref() {
                let _ = input.send(Input::Wake);
            }
        }
        let watched = state.roots.get_mut(&at).ok_or(FsError::Unavailable)?;
        let mut done: Vec<Rel> = Vec::new();
        match watched.watcher.as_mut() {
            Some(watcher) => {
                for (folder, look) in folders.iter().zip(looks) {
                    match watcher.watch_folder(ctx, &watched.root, folder, look) {
                        Ok(resolved) => done.push(resolved),
                        Err(error) => {
                            for resolved in &done {
                                watcher.unwatch_folder(resolved);
                            }
                            return Err(error.into());
                        }
                    }
                }
            }
            // Fed by hand (tests): the folders as resolved, which a restart
            // opens again.
            None => done = folders,
        }
        state.next += 1;
        let id = state.next;
        state.paths += paths;
        state.subscriptions.insert(
            id,
            Subscription {
                owner: owner.clone(),
                root: key(root),
                covers,
                folders: done,
                held: matches!(target, Target::Held(_)),
                paths,
                generation: 0,
                pending: None,
                failed: false,
            },
        );
        let changed = state.health_change();
        drop(guard);
        self.tell(changed);
        // The worker may be waiting for an event alone.
        self.shared.wake();
        Ok((format!("w{id}"), 0))
    }

    /// How many subscriptions are looked at between events.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        let state = locked(&self.shared.state);
        state.subscriptions.values().filter(|s| s.held).count()
    }

    /// What learns of each write of `writer` to the source at `root` before
    /// its change is made, for the store (`store::Echo`).
    pub(crate) fn echo<'w>(&'w self, root: &'w Arc<Root>, writer: &'w Principal) -> Echoing<'w> {
        Echoing {
            watch: self,
            root,
            writer,
        }
    }

    /// Records the core's write by `writer` to `resolved` in the source at
    /// `root`, about to be made: the revision it will leave, none for a
    /// delete. From now until it is settled or withdrawn, a window that
    /// names the path waits for it (`spec/events.md` §3), whether or not
    /// the root had a watcher when it began.
    pub(crate) fn expect(
        &self,
        root: &Arc<Root>,
        resolved: &Rel,
        revision: Option<Revision>,
        writer: &Principal,
    ) -> Expecting<'_> {
        let at = key(root);
        let recorded = Recorded {
            number: self.shared.numbered.fetch_add(1, Ordering::Relaxed) + 1,
            revision,
            writer: writer.clone(),
            at: Instant::now(),
        };
        self.shared.keep(at, resolved, |writes, _| {
            writes.making = Some(recorded.clone());
        });
        Expecting {
            shared: &self.shared,
            at,
            resolved: resolved.clone(),
            recorded,
            settled: false,
        }
    }

    /// Ends `owner`'s subscription `id`: false when it has none by that id.
    pub(crate) fn unsubscribe(&self, owner: &Principal, id: &str) -> bool {
        let Some(number) = id.strip_prefix('w').and_then(|n| n.parse::<u64>().ok()) else {
            return false;
        };
        let mut state = locked(&self.shared.state);
        if state
            .subscriptions
            .get(&number)
            .is_none_or(|s| s.owner != *owner)
        {
            return false;
        }
        state.end(number);
        self.release(&mut state);
        let changed = state.health_change();
        drop(state);
        self.tell(changed);
        true
    }

    /// Ends every subscription of `owner`, as when a guest closes.
    pub(crate) fn unsubscribe_all(&self, owner: &Principal) {
        let mut state = locked(&self.shared.state);
        let ids: Vec<u64> = state
            .subscriptions
            .iter()
            .filter(|(_, s)| s.owner == *owner)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            state.end(id);
        }
        self.release(&mut state);
        let changed = state.health_change();
        drop(state);
        self.tell(changed);
    }

    /// Ends each subscription of `owner` that `allow` no longer covers: a
    /// grant it was made under ended, so what it names, or what that
    /// resolves to, is not the owner's to watch any more
    /// (`spec/capabilities.md` §5). The others go on as they were.
    pub(crate) fn recheck(&self, owner: &Principal, allow: &dyn Fn(&Ref) -> bool) {
        let mut state = locked(&self.shared.state);
        let ids: Vec<u64> = state
            .subscriptions
            .iter()
            .filter(|(_, s)| s.owner == *owner)
            .filter(|(_, s)| {
                !s.covers.iter().all(|cover| {
                    let resolved = Ref::new(cover.named.source().clone(), cover.resolved.clone());
                    allow(&cover.named) && allow(&resolved)
                })
            })
            .map(|(id, _)| *id)
            .collect();
        if ids.is_empty() {
            return;
        }
        for id in ids {
            state.end(id);
        }
        self.release(&mut state);
        let changed = state.health_change();
        drop(state);
        self.tell(changed);
    }

    /// Stops watching the source at `root`, which left the source table:
    /// its watcher stops now, or with the last subscription that uses it.
    pub(crate) fn retire(&self, root: &Arc<Root>) {
        let mut state = locked(&self.shared.state);
        if let Some(watched) = state.roots.get_mut(&key(root)) {
            watched.retired = true;
        }
        self.release(&mut state);
    }

    /// Stops the watcher of each retired root no subscription uses, and
    /// forgets the writes recorded there.
    fn release(&self, state: &mut State) {
        let unused: Vec<usize> = state
            .roots
            .iter()
            .filter(|(at, w)| w.retired && !state.subscriptions.values().any(|s| s.root == **at))
            .map(|(at, _)| *at)
            .collect();
        if unused.is_empty() {
            return;
        }
        // The watchers stop as they are dropped, after the records' lock
        // is let go: a write never waits on one.
        let stopping: Vec<Watched> = unused
            .iter()
            .filter_map(|at| state.roots.remove(at))
            .collect();
        {
            let mut kept = locked(&self.shared.writes);
            for at in &unused {
                kept.watched.remove(at);
            }
            kept.paths.retain(|(at, _), _| !unused.contains(at));
        }
        drop(stopping);
    }

    #[cfg(test)]
    fn alive(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shared.alive)
    }

    #[cfg(test)]
    fn paths(&self) -> usize {
        locked(&self.shared.state).paths
    }

    /// How many roots have a watcher.
    #[cfg(test)]
    pub(crate) fn roots(&self) -> usize {
        locked(&self.shared.state).roots.len()
    }

    /// How many paths keep writes of the core's own.
    #[cfg(test)]
    fn writes(&self) -> usize {
        locked(&self.shared.writes).paths.len()
    }

    /// How many writes of the core's own are under way.
    #[cfg(test)]
    fn under_way(&self) -> usize {
        locked(&self.shared.writes)
            .paths
            .values()
            .filter(|w| w.making.is_some())
            .count()
    }

    /// What hears, each time a closed window waits for a write.
    #[cfg(test)]
    fn on_hold(&self) -> mpsc::Receiver<()> {
        let (told, heard) = mpsc::channel();
        *locked(&self.shared.held) = Some(told);
        heard
    }

    /// Makes the next `n` starts of a root's watcher fail.
    #[cfg(test)]
    fn fail_next_starts(&self, n: usize) {
        self.shared.fail_starts.store(n, Ordering::SeqCst);
    }

    /// How many times a root's watcher was started.
    #[cfg(test)]
    fn starts(&self) -> usize {
        self.shared.starts.load(Ordering::SeqCst)
    }

    /// Hands the worker an event as if the watcher of `root` reported it.
    #[cfg(test)]
    fn inject(&self, root: &Arc<Root>, event: Event) {
        if let Some(input) = locked(&self.shared.input).as_ref() {
            let _ = input.send(Input::Event(key(root), event));
        }
    }
}

/// What learns of each write of one writer to one source before its change
/// is made (`Watch::echo`).
pub(crate) struct Echoing<'w> {
    watch: &'w Watch,
    root: &'w Arc<Root>,
    writer: &'w Principal,
}

impl store::Echo for Echoing<'_> {
    fn expect<'e>(
        &'e self,
        target: &Ref,
        after: Option<&Revision>,
    ) -> Box<dyn store::Expected + 'e> {
        Box::new(
            self.watch
                .expect(self.root, target.rel(), after.cloned(), self.writer),
        )
    }
}

/// A write of the core's own under way (`Watch::expect`): settled once it
/// succeeded, and withdrawn when it is dropped unsettled.
pub(crate) struct Expecting<'w> {
    shared: &'w Shared,
    at: usize,
    resolved: Rel,
    recorded: Recorded,
    settled: bool,
}

impl Expecting<'_> {
    /// The write succeeded: its change is the core's own for `WRITE_TTL`
    /// from now, while the path holds what it left, if the root has a
    /// watcher; a window waiting for it is judged now.
    pub(crate) fn settle(mut self) {
        self.settled = true;
        let number = self.recorded.number;
        let done = Recorded {
            at: Instant::now(),
            ..self.recorded.clone()
        };
        self.shared
            .keep(self.at, &self.resolved, |writes, watched| {
                if writes.making.as_ref().map(|w| w.number) == Some(number) {
                    writes.making = None;
                }
                // The last success, or none: an earlier one is no longer
                // what the core left there.
                writes.done = watched.then_some(done);
            });
        self.shared.wake();
    }
}

impl store::Expected for Expecting<'_> {
    fn settle(self: Box<Self>) {
        Expecting::settle(*self);
    }
}

impl Drop for Expecting<'_> {
    /// Withdraws a write that did not succeed: the path's last write that
    /// did stays as it was, and a window waiting for it is judged now.
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        {
            let mut kept = locked(&self.shared.writes);
            let at = (self.at, self.resolved.clone());
            if let Some(writes) = kept.paths.get_mut(&at)
                && writes.making.as_ref().map(|w| w.number) == Some(self.recorded.number)
            {
                writes.making = None;
                if writes.is_empty() {
                    kept.paths.remove(&at);
                }
            }
        }
        self.shared.wake();
    }
}

/// A watch fed by hand, seen from a test: it opens a window for a change
/// and closes it at once, whenever the test asks (`Watch::seer`).
#[cfg(test)]
pub(crate) struct Seer(Arc<Shared>);

#[cfg(test)]
impl Seer {
    /// What a window opened by a change of `target` says as it closes, at
    /// once: nothing when no subscription watches its source, or while the
    /// window waits for a write under way.
    pub(crate) fn see(&self, target: &Ref) -> Vec<Invalidation> {
        let at = locked(&self.0.state)
            .roots
            .iter()
            .find(|(_, w)| w.root.source() == target.source())
            .map(|(at, _)| *at);
        let Some(at) = at else {
            return Vec::new();
        };
        let t0 = Instant::now();
        self.0
            .note(at, &Event::Changed(vec![target.rel().clone()]), t0);
        self.0.due(t0 + self.0.window)
    }

    /// What the windows still open say once they close.
    pub(crate) fn close(&self) -> Vec<Invalidation> {
        self.0.due(Instant::now() + self.0.window)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Stop the roots' watchers first, then the worker, and wait for it.
        locked(&self.shared.state).roots.clear();
        locked(&self.shared.writes).watched.clear();
        if let Some(worker) = locked(&self.worker).take() {
            let _ = worker.input.send(Input::Stop);
            let _ = worker.thread.join();
        }
    }
}

impl State {
    /// How long until the files of a [`Target::Held`] are looked at again:
    /// none where no subscription has any, and where the system tells each
    /// write as it is made.
    fn next_look(&self, now: Instant) -> Option<Duration> {
        if !RECURSIVE || !self.subscriptions.values().any(|s| s.held) {
            return None;
        }
        Some(self.looked.map_or(Duration::ZERO, |at| {
            (at + HELD_EVERY).saturating_duration_since(now)
        }))
    }

    /// Watches again the folders of every subscription on the root `at`,
    /// after its watcher started again; a subscription whose folder cannot
    /// be watched any more has failed.
    fn rewatch(&mut self, ctx: &Ctx, at: usize) {
        let Some(watched) = self.roots.get_mut(&at) else {
            return;
        };
        for subscription in self.subscriptions.values_mut() {
            if subscription.root != at {
                continue;
            }
            subscription.failed = false;
            let mut kept = Vec::new();
            for folder in &subscription.folders {
                let again = match watched.watcher.as_mut() {
                    Some(watcher) => {
                        watcher.watch_folder(ctx, &watched.root, folder, Look::default())
                    }
                    None => watched
                        .root
                        .open_dir(ctx, folder)
                        .map(|o| o.resolved().rel().clone()),
                };
                match again {
                    Ok(resolved) => kept.push(resolved),
                    Err(_) => subscription.failed = true,
                }
            }
            subscription.folders = kept;
        }
    }

    /// Opens a `rescan` window for every subscription on the root `at`.
    fn rescan(&mut self, at: usize, now: Instant) {
        for subscription in self.subscriptions.values_mut() {
            if subscription.root != at {
                continue;
            }
            let pending = subscription.pending.get_or_insert_with(|| Pending {
                since: now,
                refs: BTreeMap::new(),
                reason: Reason::Rescan,
            });
            pending.reason = Reason::Rescan;
            for cover in &subscription.covers {
                pending.refs.insert(
                    cover.named.to_string(),
                    (cover.named.clone(), cover.resolved.clone()),
                );
            }
        }
    }

    /// The health now, told when it differs from the last, with the
    /// principals holding subscriptions.
    fn health_change(&mut self) -> Option<Notice> {
        let mut unwatched: Vec<String> = Vec::new();
        let mut in_use = 0;
        for (at, watched) in &self.roots {
            if !self.subscriptions.values().any(|s| s.root == *at) {
                continue;
            }
            in_use += 1;
            if watched.failed {
                unwatched.push(watched.root.source().to_string());
            }
        }
        unwatched.sort_unstable();
        unwatched.dedup();
        let lost = self.subscriptions.values().filter(|s| s.failed).count();
        let state = if in_use > 0 && unwatched.len() == in_use {
            HealthState::Failed
        } else if !unwatched.is_empty() || lost > 0 {
            HealthState::Degraded
        } else {
            HealthState::Running
        };
        if state == self.health {
            return None;
        }
        self.health = state;
        let mut detail = Vec::new();
        if !unwatched.is_empty() {
            detail.push(format!("not watching {}", unwatched.join(", ")));
        }
        if lost > 0 {
            detail.push(format!("{lost} subscriptions lost a folder"));
        }
        let mut owners: Vec<Principal> = Vec::new();
        for subscription in self.subscriptions.values() {
            if !owners.contains(&subscription.owner) {
                owners.push(subscription.owner.clone());
            }
        }
        Some(Notice::Health(
            Health {
                state,
                detail: (!detail.is_empty()).then(|| detail.join("; ")),
            },
            owners,
        ))
    }

    fn end(&mut self, id: u64) {
        let Some(ended) = self.subscriptions.remove(&id) else {
            return;
        };
        self.paths = self.paths.saturating_sub(ended.paths);
        if let Some(watcher) = self
            .roots
            .get_mut(&ended.root)
            .and_then(|w| w.watcher.as_mut())
        {
            for folder in &ended.folders {
                watcher.unwatch_folder(folder);
            }
        }
    }
}

/// What a target covers, resolved, and the folders to watch for it.
fn resolve(ctx: &Ctx, root: &Root, target: &Target) -> Result<(Vec<Cover>, Vec<Rel>), FsError> {
    let mut covers = Vec::new();
    let mut folders: Vec<Rel> = Vec::new();
    match target {
        Target::Files(files) | Target::Held(files) => {
            for file in files {
                let resolved = match root.stat(ctx, file.rel()) {
                    Ok(meta) if meta.kind == Kind::File => meta.resolved.rel().clone(),
                    Ok(_) => return Err(FsError::IsFolder),
                    Err(FsError::NotFound) => {
                        // A file that does not exist yet: its folder must.
                        let (Some(parent), Some(name)) = (file.rel().parent(), file.rel().name())
                        else {
                            return Err(FsError::NotFound);
                        };
                        let folder = root.stat(ctx, &parent)?;
                        if folder.kind != Kind::Folder {
                            return Err(FsError::NotAFolder);
                        }
                        folder
                            .resolved
                            .rel()
                            .join(name)
                            .map_err(|_| FsError::InvalidName)?
                    }
                    Err(error) => return Err(error),
                };
                let folder = resolved.parent().unwrap_or_else(Rel::root);
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
                covers.push(Cover {
                    resolved,
                    named: file.clone(),
                    folder: false,
                });
            }
        }
        Target::Folder(folder) => {
            let meta = root.stat(ctx, folder.rel())?;
            if meta.kind != Kind::Folder {
                return Err(FsError::NotAFolder);
            }
            let resolved = meta.resolved.rel().clone();
            folders.push(resolved.clone());
            covers.push(Cover {
                resolved,
                named: folder.clone(),
                folder: true,
            });
        }
    }
    Ok((covers, folders))
}

impl Cover {
    /// The Ref by which this cover names `rel`, when it covers it.
    fn names(&self, rel: &Rel) -> Option<Ref> {
        if *rel == self.resolved {
            return Some(self.named.clone());
        }
        if !self.folder {
            return None;
        }
        let name = rel.name()?;
        (rel.parent().as_ref() == Some(&self.resolved))
            .then(|| self.named.join(name).ok())
            .flatten()
    }
}

/// What the path `rel` holds: the revision of its bytes, none when no file
/// is there; unknown when it cannot be read.
fn holding(root: &Root, rel: &Rel) -> Option<Option<Revision>> {
    let ctx = Ctx::with_deadline(Instant::now() + DIGEST_TIMEOUT);
    match store::revision_of(&ctx, root, rel, &|_| true) {
        Ok((revision, _)) => Some(Some(revision)),
        Err(StoreError::Fs(FsError::NotFound)) => Some(None),
        Err(_) => None,
    }
}

impl Shared {
    /// Changes what is kept of the core's writes to `resolved` in the root
    /// `at` with `change`, told whether that root has a watcher, as one step
    /// for every window (`Kept::change`). It takes the records' lock alone:
    /// a write calls it under the lock of its folder.
    fn keep(&self, at: usize, resolved: &Rel, change: impl FnOnce(&mut Writes, bool)) {
        locked(&self.writes).change((at, resolved.clone()), Instant::now(), change);
    }

    /// Tells the worker, if one runs, to look at its windows again: a write
    /// they may wait for has ended. Called with no other lock held.
    fn wake(&self) {
        if let Some(input) = locked(&self.input).as_ref() {
            let _ = input.send(Input::Wake);
        }
    }

    /// Tells the worker, if one runs, that the watcher of the root `at`
    /// started.
    fn began(&self, at: usize) {
        if let Some(input) = locked(&self.input).as_ref() {
            let _ = input.send(Input::Began(at));
        }
    }

    /// Tells `touched` what was learned of the source of the root `at`,
    /// with no lock held.
    fn touch(&self, at: usize, touch: Touch<'_>) {
        let source = locked(&self.state)
            .roots
            .get(&at)
            .map(|w| w.root.source().clone());
        if let Some(source) = source {
            (self.touched)(&source, touch);
        }
    }

    fn run(&self, input: &mpsc::Receiver<Input>) {
        loop {
            let received = match self.next_due(Instant::now()) {
                Some(wait) => input.recv_timeout(wait),
                None => input.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match received {
                Ok(Input::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Input::Event(root, Event::Failed(_))) => {
                    if let Some(notice) = self.recover(root, Instant::now()) {
                        (self.deliver)(notice);
                    }
                }
                Ok(Input::Began(root)) => self.touch(root, Touch::Began),
                Ok(Input::Event(root, event)) => self.note(root, &event, Instant::now()),
                Ok(Input::Wake) | Err(RecvTimeoutError::Timeout) => {}
            }
            #[cfg(target_os = "macos")]
            self.look_again(Instant::now());
            for invalidation in self.due(Instant::now()) {
                (self.deliver)(Notice::Invalidated(invalidation));
            }
        }
    }

    /// Starts the watcher of `root`, keyed `at`, reporting to the worker;
    /// none where events are fed by hand.
    fn start(&self, root: &Arc<Root>, at: usize) -> Result<Option<RootWatcher>, FsError> {
        #[cfg(test)]
        {
            self.starts.fetch_add(1, Ordering::SeqCst);
            if self
                .fail_starts
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
            {
                return Err(FsError::Io(std::io::ErrorKind::Other));
            }
        }
        if !self.system {
            return Ok(None);
        }
        let input = locked(&self.input).clone().ok_or(FsError::Unavailable)?;
        RootWatcher::start(root, move |event| {
            let _ = input.send(Input::Event(at, event));
        })
        .map(Some)
    }

    /// Starts the failed watcher of the root `at` again, at most
    /// `WatchRecoveryAttempts` times since it was last asked for, and opens
    /// a `rescan` window for its subscriptions: the health, if it changed.
    fn recover(&self, at: usize, now: Instant) -> Option<Notice> {
        let max = WATCH_RECOVERY_ATTEMPTS;
        let mut state = locked(&self.state);
        let watched = state.roots.get_mut(&at)?;
        if watched.failed {
            return None;
        }
        watched.watcher = None;
        let root = Arc::clone(&watched.root);
        loop {
            if watched.attempts >= max {
                watched.failed = true;
                break;
            }
            watched.attempts += 1;
            if let Ok(watcher) = self.start(&root, at) {
                watched.watcher = watcher;
                break;
            }
        }
        if !watched.failed {
            // Its time runs from now: starting a stream can be slow, and a
            // folder that is there is not lost for want of time.
            state.rewatch(&Ctx::with_deadline(Instant::now() + DIGEST_TIMEOUT), at);
        }
        state.rescan(at, now);
        state.health_change()
    }

    /// Looks at the files of each [`Target::Held`] every `HELD_EVERY`, and
    /// tells what changed as an event would: FSEvents tells a write when
    /// the program that made it closes the file, and one that fills a
    /// database may keep it open for days.
    #[cfg(target_os = "macos")]
    fn look_again(&self, now: Instant) {
        let mut state = locked(&self.state);
        if state.next_look(now) != Some(Duration::ZERO) {
            return;
        }
        state.looked = Some(now);
        let held: Vec<_> = state
            .subscriptions
            .values()
            .filter(|s| s.held)
            .filter_map(|s| {
                let watcher = state.roots.get(&s.root)?.watcher.as_ref()?;
                let rels: Vec<Rel> = s.covers.iter().map(|c| c.resolved.clone()).collect();
                Some((s.root, watcher.glance(), rels))
            })
            .collect();
        drop(state);
        for (root, glance, rels) in held {
            let changed = glance.changed(rels);
            if !changed.is_empty() {
                self.note(root, &Event::Changed(changed), now);
            }
        }
    }

    /// How long until the first pending window closes, if any is open: a
    /// closed window that waits for a write under way closes when it may
    /// wait no longer, or sooner when the write ends (`Shared::wake`). Or
    /// until files are to be looked at again (`State::next_look`).
    fn next_due(&self, now: Instant) -> Option<Duration> {
        let state = locked(&self.state);
        let kept = locked(&self.writes);
        state
            .subscriptions
            .values()
            .filter_map(|s| {
                let pending = s.pending.as_ref()?;
                let close = pending.since + self.window;
                let waits = close <= now
                    && pending.reason != Reason::Rescan
                    && pending.refs.values().any(|(_, rel)| {
                        kept.paths
                            .get(&(s.root, rel.clone()))
                            .is_some_and(|w| w.making.is_some())
                    });
                let at = if waits { close + self.hold } else { close };
                Some(at.saturating_duration_since(now))
            })
            .chain(state.next_look(now))
            .min()
    }

    /// Adds an event of the root keyed `root` to the windows of the
    /// subscriptions it covers, opening a window where none is open.
    fn note(&self, root: usize, event: &Event, now: Instant) {
        let mut state = locked(&self.state);
        for subscription in state.subscriptions.values_mut() {
            if subscription.root != root {
                continue;
            }
            let (refs, reason): (Vec<(Ref, Rel)>, Reason) = match event {
                Event::Changed(rels) => (
                    rels.iter()
                        .flat_map(|rel| {
                            subscription
                                .covers
                                .iter()
                                .filter_map(|c| c.names(rel).map(|named| (named, rel.clone())))
                        })
                        .collect(),
                    Reason::External,
                ),
                Event::Same(_) => continue,
                // Lost events (a failed watcher goes to `recover`):
                // everything covered may have changed.
                Event::Rescan | Event::Failed(_) => (
                    subscription
                        .covers
                        .iter()
                        .map(|c| (c.named.clone(), c.resolved.clone()))
                        .collect(),
                    Reason::Rescan,
                ),
            };
            if refs.is_empty() {
                continue;
            }
            let pending = subscription.pending.get_or_insert_with(|| Pending {
                since: now,
                refs: BTreeMap::new(),
                reason,
            });
            pending.reason = pending.reason.max(reason);
            for (named, rel) in refs {
                pending.refs.insert(named.to_string(), (named, rel));
            }
        }
        drop(state);
        self.touch(
            root,
            match event {
                Event::Changed(rels) => Touch::Changed(rels),
                Event::Same(rels) => Touch::Same(rels),
                Event::Rescan | Event::Failed(_) => Touch::Lost,
            },
        );
    }

    /// The invalidations whose windows closed by `now`, each with its
    /// subscription's next generation. A window that names a path the core
    /// is still writing waits, at most `hold` past its close. A change the
    /// core itself made is `self` for other subscribers and left out for
    /// its writer; a window left with nothing sends nothing.
    fn due(&self, now: Instant) -> Vec<Invalidation> {
        let verdicts = self.judge(now);
        let mut state = locked(&self.state);
        let mut out = Vec::new();
        for (id, subscription) in &mut state.subscriptions {
            let Some(pending) = subscription.pending.as_ref() else {
                continue;
            };
            let close = pending.since + self.window;
            if close > now {
                continue;
            }
            if pending.reason != Reason::Rescan
                && now < close + self.hold
                && pending.refs.values().any(|(_, rel)| {
                    matches!(
                        verdicts.get(&(subscription.root, rel.clone())),
                        Some(Verdict::Busy)
                    )
                })
            {
                #[cfg(test)]
                if let Some(held) = locked(&self.held).as_ref() {
                    let _ = held.send(());
                }
                continue;
            }
            let Some(pending) = subscription.pending.take() else {
                continue;
            };
            let mut refs: Vec<Ref> = Vec::new();
            let mut external = false;
            for (named, rel) in pending.refs.into_values() {
                if pending.reason == Reason::Rescan {
                    refs.push(named);
                    continue;
                }
                match verdicts.get(&(subscription.root, rel)) {
                    Some(Verdict::Own(writer)) if *writer == subscription.owner => {}
                    Some(Verdict::Own(_)) => refs.push(named),
                    // Still being written past the wait, or not as the
                    // core's last success there left it.
                    Some(Verdict::Busy) | None => {
                        external = true;
                        refs.push(named);
                    }
                }
            }
            if refs.is_empty() {
                continue;
            }
            let reason = match pending.reason {
                Reason::Rescan => Reason::Rescan,
                _ if external => Reason::External,
                _ => Reason::Own,
            };
            subscription.generation += 1;
            if refs.len() > REFS_MAX
                && let Some(folder) = subscription.covers.iter().find(|c| c.folder)
            {
                refs = vec![folder.named.clone()];
            }
            out.push(Invalidation {
                owner: subscription.owner.clone(),
                subscription: format!("w{id}"),
                generation: subscription.generation,
                refs,
                reason,
            });
        }
        out
    }

    /// What the core's writes make of each recorded path that a window
    /// closed by `now` names. A path with a write under way is busy, and is
    /// not read. Each other path whose last success is kept is read once,
    /// with no lock held while reading, and judged by what is kept once it
    /// is read: a write begun meanwhile leaves it busy, and one that
    /// succeeded meanwhile leaves it busy for the next look, since the read
    /// may come before or after that write's change.
    fn judge(&self, now: Instant) -> HashMap<(usize, Rel), Verdict> {
        let mut verdicts = HashMap::new();
        let mut named: HashMap<(usize, Rel), (Arc<Root>, Recorded)> = HashMap::new();
        {
            let state = locked(&self.state);
            let kept = locked(&self.writes);
            for subscription in state.subscriptions.values() {
                let Some(pending) = subscription.pending.as_ref() else {
                    continue;
                };
                let close = pending.since + self.window;
                if close > now || pending.reason == Reason::Rescan {
                    continue;
                }
                let Some(watched) = state.roots.get(&subscription.root) else {
                    continue;
                };
                let found: Vec<((usize, Rel), bool, Option<Recorded>)> = pending
                    .refs
                    .values()
                    .filter_map(|(_, rel)| {
                        let path = (subscription.root, rel.clone());
                        let writes = kept.paths.get(&path)?;
                        let done = writes.live(now).cloned();
                        Some((path, writes.making.is_some(), done))
                    })
                    .collect();
                let busy = found.iter().any(|(_, making, _)| *making);
                for (path, making, done) in found {
                    if making {
                        verdicts.insert(path, Verdict::Busy);
                    } else if let Some(done) = done
                        && !(busy && now < close + self.hold)
                    {
                        // A window that waits is judged when it stops.
                        named.insert(path, (Arc::clone(&watched.root), done));
                    }
                }
            }
        }
        for (path, (root, done)) in named {
            let holds = holding(&root, &path.1);
            let mut kept = locked(&self.writes);
            let Some(writes) = kept.paths.get_mut(&path) else {
                continue;
            };
            if writes.making.is_some()
                || writes.done.as_ref().map(|w| w.number) != Some(done.number)
            {
                verdicts.insert(path, Verdict::Busy);
            } else if holds.as_ref() == Some(&done.revision) {
                verdicts.insert(path, Verdict::Own(done.writer));
            } else {
                // Changed since: the path is someone else's until the core
                // writes it again.
                writes.done = None;
                if writes.is_empty() {
                    kept.paths.remove(&path);
                }
            }
        }
        verdicts
    }
}

/// What the core's writes make of one path a closed window names; a path
/// with none is `external`.
enum Verdict {
    /// The core is writing it: the window waits, at most `hold` past its
    /// close, and is `external` after that.
    Busy,
    /// It holds what the core's last write there that succeeded left, by
    /// this writer.
    Own(Principal),
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
