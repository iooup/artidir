//! The source table (`spec/refs-and-storage.md` §1): the sources a
//! dispatcher serves, given by its host or read from `sources.json` in
//! machine state, and the changes `source.setMain`, `source.mount`, and
//! `source.unmount` make to it. A request sees one snapshot throughout.

use super::{ConfigError, Dispatcher, SourceConfig};
use crate::ctx::{Ctx, Stop};
use crate::fsroot::{ABOVE_MAX, FsError, Root, rel_below};
use crate::prefs::{self, SettingsError};
use crate::refs::{Rel, SourceId};
use crate::rpc::api::{Source as SourceInfo, SourceKind};
use crate::seed;
use crate::store::StoreError;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

/// A mounted source: available when its root opened and its folder
/// overlaps neither artidir's machine state nor an earlier source's.
pub(crate) struct Source {
    pub(crate) id: SourceId,
    pub(crate) path: PathBuf,
    /// The open root requests reach: none where the folder did not open,
    /// or overlaps machine state or an earlier source's.
    pub(crate) root: Option<Arc<Root>>,
    /// The folder as it opened, kept while the table keeps it, available
    /// or not: none where it did not open.
    pub(crate) placed: Option<Arc<Placed>>,
    /// The earlier source whose folder this one's is, is inside, or is
    /// around: while it does, this one has no root open
    /// (`spec/refs-and-storage.md` §1).
    pub(crate) overlaps: Option<SourceId>,
    /// Whether this source's folder is, is inside, or is around artidir's
    /// machine state: while it does, it has no root open.
    pub(crate) machine_state: bool,
}

impl Source {
    /// The source as `source.list` and `source.changed` give it: its id,
    /// its kind, its folder's name, whether its root is open, and why it
    /// is not, where it overlaps.
    pub(crate) fn info(&self) -> SourceInfo {
        SourceInfo {
            available: self.root.is_some(),
            id: self.id.to_string(),
            kind: if self.id.is_main() {
                SourceKind::Main
            } else {
                SourceKind::Mounted
            },
            machine_state: self.machine_state.then_some(true),
            name: self
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.id.to_string()),
            overlaps: self.overlaps.as_ref().map(SourceId::to_string),
        }
    }
}

/// Where a folder lies, as the system has it: its (device, inode), those
/// of the folders above it, whether they reach the top, the path the
/// system keeps for it, and, on macOS, its path with no firmlink in it and
/// the folder its volume is mounted at. Never the path the user typed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    identity: (u64, u64),
    above: Vec<(u64, u64)>,
    whole: bool,
    path: Option<Vec<u8>>,
    unlinked: Option<Vec<u8>>,
    volume: Option<Vec<u8>>,
}

/// Whether the system names some folders by a path of their own that does
/// not lead through their volume's folder: macOS's firmlinks.
const FIRMLINKS: bool = cfg!(target_os = "macos");

/// Whether a folder is told by the path the system keeps for it, and not
/// by the walk by `..` alone: iOS, which is not asked where a volume is
/// mounted (`Root::volume`). The path it keeps leads through that folder,
/// since Apple builds its kernel with no firmlinks (xnu's
/// `config/MASTER.arm64.iPhoneOS` leaves out `config_firmlinks`).
const BY_PATH: bool = cfg!(target_os = "ios");

impl Place {
    fn of(ctx: &Ctx, root: &Root) -> Place {
        let above = root.above(ctx);
        Place {
            identity: root.identity(),
            above: above.folders,
            whole: above.whole,
            path: root.real_path().ok(),
            unlinked: root.path_without_firmlinks(),
            volume: root.volume(),
        }
    }

    /// The paths that lead to this folder: the one the system keeps; on
    /// macOS the one with no firmlink in it, through
    /// `/System/Volumes/Data` for a folder of the data volume or a volume
    /// mounted in one; and the one the system keeps joined below the
    /// folder its volume is mounted at, where it does not start there,
    /// which finds the data volume's folders where the system gives no
    /// path without firmlinks.
    fn paths(&self) -> Vec<Vec<u8>> {
        let mut paths: Vec<Vec<u8>> = self.path.iter().cloned().collect();
        for path in self.unlinked.iter().cloned().chain(self.through()) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths
    }

    /// The path the system keeps, joined below the folder its volume is
    /// mounted at, where it does not start there: on macOS, a folder of
    /// the data volume by its path through `/System/Volumes/Data`.
    fn through(&self) -> Option<Vec<u8>> {
        let (path, volume) = self.path.as_deref().zip(self.volume.as_deref())?;
        let volume = volume.strip_suffix(b"/").unwrap_or(volume);
        (!volume.is_empty() && !lies_below(volume, path)).then(|| [volume, path].concat())
    }

    /// Whether this folder is `other`'s or lies inside it, by what each
    /// holds of itself: they are one folder, `other` is among the folders
    /// above this one, or the path the system keeps for this one lies
    /// below `other`'s. A link, another spelling of a name on a volume that
    /// does not tell them apart, and a folder moved since it opened all
    /// reach the same device and inode.
    fn within(&self, other: &Place) -> bool {
        self.identity == other.identity || self.above.contains(&other.identity) || {
            let theirs = other.paths();
            self.paths()
                .iter()
                .any(|here| theirs.iter().any(|there| lies_below(there, here)))
        }
    }

    /// Whether no route can tell what holds this folder: the walk by `..`
    /// ended before the top and the system gives no path. Where the system
    /// names folders by firmlinks, whose `..` need not pass the folders
    /// that hold them, also a folder on a volume not mounted at `/`, or on
    /// one the system does not name, for which the system gives no path
    /// with no firmlink in it and whose kept path starts at its volume's
    /// folder, as a volume mounted in a firmlinked folder's does; and on
    /// iOS, a folder with no path, unless its volume is mounted at `/`,
    /// which nothing there says.
    fn undecided(&self) -> bool {
        let root_volume = self.volume.as_deref() == Some(b"/".as_slice());
        if FIRMLINKS && !root_volume && self.unlinked.is_none() && self.through().is_none() {
            return true;
        }
        if BY_PATH && self.path.is_none() && !root_volume {
            return true;
        }
        self.path.is_none() && self.unlinked.is_none() && !self.whole
    }
}

/// The names of `path`, top first.
fn names_of(path: &[u8]) -> Vec<&OsStr> {
    path.split(|b| *b == b'/')
        .filter(|name| !name.is_empty())
        .map(OsStr::from_bytes)
        .collect()
}

/// Whether one folder lies in another, as far as can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lies {
    Inside,
    Apart,
    /// Neither route can tell (`spec/refs-and-storage.md` §1).
    Unknown,
}

/// A folder open as a source's, or as machine state's, with where it
/// lies, read once when it opened: a table that keeps the folder reads
/// nothing of it again, so a volume that does not answer holds up only
/// the table that opens it. What it found of other folders lying inside
/// it by the names below it is kept with it, by those folders' places.
pub(crate) struct Placed {
    root: Arc<Root>,
    place: Place,
    held: Mutex<Vec<(Place, Lies)>>,
}

impl Placed {
    pub(crate) fn new(ctx: &Ctx, root: Arc<Root>) -> Placed {
        Placed {
            place: Place::of(ctx, &root),
            root,
            held: Mutex::new(Vec::new()),
        }
    }

    /// The same folder, with where it lies read again now: a mount or a
    /// `source.setMain` judges where each folder is, not where it was
    /// when it opened.
    fn fresh(&self, ctx: &Ctx) -> Placed {
        Placed::new(ctx, Arc::clone(&self.root))
    }

    fn held(&self) -> MutexGuard<'_, Vec<(Place, Lies)>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the folder at `other` lies inside this one by the names
    /// below it: the trailing names of each path that leads to `other`,
    /// from the longest down to its last name, opened inside this folder,
    /// never through a link, and found to be `other` by device and inode.
    /// So a folder the system names elsewhere, as macOS names the data
    /// volume's folders by their firmlinks (`/Users`, not
    /// `/System/Volumes/Data/Users`), is found inside the folder that holds
    /// it under its own names, the data volume's or one above it. A folder
    /// with no path is apart; a step that cannot be told now, or names more
    /// than `ABOVE_MAX` deep, make it unknown, which is not kept.
    fn holds_by_names(&self, ctx: &Ctx, other: &Place) -> Lies {
        if let Some((_, lies)) = self.held().iter().find(|(place, _)| place == other) {
            return *lies;
        }
        let mut lies = Lies::Apart;
        'paths: for path in other.paths() {
            let names = names_of(&path);
            for start in 0..names.len() {
                let tail = &names[start..];
                if tail.len() > ABOVE_MAX {
                    lies = Lies::Unknown;
                    continue;
                }
                match self.root.identity_at(ctx, tail) {
                    Ok(Some(found)) if found == other.identity => {
                        lies = Lies::Inside;
                        break 'paths;
                    }
                    Ok(_) => {}
                    Err(_) => lies = Lies::Unknown,
                }
            }
        }
        // What cannot be told now is asked again, and a request stopped on
        // the way keeps nothing it found.
        if lies != Lies::Unknown && ctx.check().is_ok() {
            self.held().push((other.clone(), lies));
        }
        lies
    }

    /// Whether this folder is `other`'s or lies inside it: by what each
    /// holds of itself, then by the names below `other`.
    pub(crate) fn within(&self, ctx: &Ctx, other: &Placed) -> Lies {
        if self.place.within(&other.place) {
            return Lies::Inside;
        }
        match other.holds_by_names(ctx, &self.place) {
            Lies::Apart if self.place.undecided() => Lies::Unknown,
            lies => lies,
        }
    }

    /// Whether this folder and `other` overlap: one is, or lies inside,
    /// the other.
    pub(crate) fn overlaps(&self, ctx: &Ctx, other: &Placed) -> Lies {
        match (self.within(ctx, other), other.within(ctx, self)) {
            (Lies::Inside, _) | (_, Lies::Inside) => Lies::Inside,
            (Lies::Unknown, _) | (_, Lies::Unknown) => Lies::Unknown,
            _ => Lies::Apart,
        }
    }

    /// Keeps only what was found of the folders at `places`.
    fn keep_only(&self, places: &[&Place]) {
        self.held().retain(|(place, _)| places.contains(&place));
    }
}

/// Whether the path `object` is `root` or lies below it, by whole names.
fn lies_below(root: &[u8], object: &[u8]) -> bool {
    let root = root.strip_suffix(b"/").unwrap_or(root);
    object == root
        || object
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with(b"/"))
}

/// How a folder stands to machine state and the sources whose folders open
/// in the table, where `source.mount` or `source.setMain` cannot take it
/// (`spec/refs-and-storage.md` §1).
#[derive(Debug)]
pub(crate) enum Overlap {
    /// The folder is the source's own or lies inside it: at `at` there,
    /// where the source is available and a Ref names it.
    In { source: SourceId, at: Option<Rel> },
    /// The folder holds these sources' folders.
    Around(Vec<SourceId>),
    /// The folder is, is inside, or is around artidir's machine state.
    MachineState,
    /// Where the folder lies against these sources, or machine state,
    /// cannot be told now.
    Unknown {
        sources: Vec<SourceId>,
        machine_state: bool,
    },
}

/// Opens each source; one whose root cannot be opened stays listed,
/// unavailable. An available source of `open` with the same id and folder
/// keeps its open folder and what was read of where it lies, and with them
/// the stream that watches it (`spec/events.md` §1): a table reads nothing
/// of a folder it keeps. Any other is opened by its path again. Then, in
/// order, `main` first, a source whose folder is, is inside, or is around
/// machine state's (`state`), or an earlier available source's, stays
/// listed, unavailable, saying which, and requests reach no root of it.
/// A source whose root did not open is not judged until a table opens it;
/// what cannot be told counts as apart here, where `source.mount` and
/// `source.setMain` refuse it.
pub(crate) fn open_sources(
    ctx: &Ctx,
    configs: Vec<SourceConfig>,
    open: &[Source],
    state: Option<&Placed>,
) -> Result<Vec<Source>, ConfigError> {
    let mut sources: Vec<Source> = Vec::new();
    for source in configs {
        let id =
            SourceId::parse(&source.id).map_err(|_| ConfigError::SourceId(source.id.clone()))?;
        if sources.iter().any(|s| s.id == id) {
            return Err(ConfigError::DuplicateSource(source.id));
        }
        // Only an available source's folder is kept: one listed overlapping
        // or holding machine state is opened by its path again, where
        // another folder may lie now.
        let placed = open
            .iter()
            .find(|o| o.id == id && o.path == source.root && o.root.is_some())
            .and_then(|o| o.placed.clone())
            .or_else(|| {
                #[cfg(test)]
                held::at(&source.root);
                let root = Root::open(ctx, id.clone(), &source.root).ok()?;
                Some(Arc::new(Placed::new(ctx, Arc::new(root))))
            });
        sources.push(Source {
            id,
            path: source.root,
            root: placed.as_ref().map(|placed| Arc::clone(&placed.root)),
            placed,
            overlaps: None,
            machine_state: false,
        });
    }
    let mut kept: Vec<(SourceId, Arc<Placed>)> = Vec::new();
    for source in &mut sources {
        let Some(placed) = source.placed.clone() else {
            continue;
        };
        if state.is_some_and(|state| placed.overlaps(ctx, state) == Lies::Inside) {
            source.machine_state = true;
            source.root = None;
            continue;
        }
        match kept
            .iter()
            .find(|(_, earlier)| placed.overlaps(ctx, earlier) == Lies::Inside)
        {
            Some((earlier, _)) => {
                source.overlaps = Some(earlier.clone());
                source.root = None;
            }
            None => kept.push((source.id.clone(), placed)),
        }
    }
    let places: Vec<&Place> = sources
        .iter()
        .filter_map(|source| source.placed.as_deref())
        .chain(state)
        .map(|placed| &placed.place)
        .collect();
    for placed in sources
        .iter()
        .filter_map(|s| s.placed.as_deref())
        .chain(state)
    {
        placed.keep_only(&places);
    }
    Ok(sources)
}

/// Why `source.setMain`, `source.mount`, or `source.unmount` could not
/// change the sources.
#[derive(Debug)]
pub(crate) enum SourcesError {
    /// The sources were given, not read from machine state.
    NotMachine,
    /// The folder cannot be opened.
    Unavailable,
    /// The workspace cannot be unmounted.
    Workspace,
    /// No mounted source has that id.
    Unknown,
    /// The folder overlaps machine state or a source, or where it lies
    /// cannot be told.
    Overlap(Overlap),
    Settings(prefs::SettingsError),
}

/// The longest source id, in bytes (`spec/refs-and-storage.md` §1).
const SOURCE_ID_MAX: usize = 32;

/// A source id from a folder's name (`spec/refs-and-storage.md` §1):
/// lowercased, each run of other characters one `-`, no `-` at either end,
/// at most 32 bytes, and `folder` when nothing is left.
pub(crate) fn source_id_from(name: &str) -> String {
    let mut id = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            id.push(c);
        } else if !id.ends_with('-') {
            id.push('-');
        }
    }
    let id: String = id.trim_matches('-').chars().take(SOURCE_ID_MAX).collect();
    let id = id.trim_end_matches('-');
    if id.is_empty() {
        "folder".to_owned()
    } else {
        id.to_owned()
    }
}

/// `base`, or `base` shortened with the first suffix `-2`, `-3`, … that
/// `taken` does not hold, within 32 bytes.
fn unique_source_id(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_owned();
    }
    let mut n: u32 = 2;
    loop {
        let suffix = format!("-{n}");
        let room = SOURCE_ID_MAX.saturating_sub(suffix.len()).min(base.len());
        let head = base.get(..room).unwrap_or(base).trim_end_matches('-');
        let candidate = format!("{head}{suffix}");
        if !taken(&candidate) {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

/// One snapshot of the source table; a request sees one throughout.
pub(crate) type Sources = Arc<Vec<Source>>;

/// `sources.json` in machine state (`spec/refs-and-storage.md` §6).
pub(crate) const SOURCES: &str = "sources.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourcesFile {
    #[serde(default = "one")]
    pub(crate) version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) main: Option<PathBuf>,
    #[serde(default)]
    pub(crate) sources: Vec<SourceEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceEntry {
    pub(crate) id: String,
    pub(crate) root: PathBuf,
}

fn one() -> u32 {
    1
}

/// The size and time of `sources.json`; none when it is absent.
type Stamp = Option<(u64, Option<SystemTime>)>;

/// Sources that come from machine state: the default workspace folder,
/// and who reads `sources.json` again now.
pub(super) struct Machine {
    pub(super) workspace: PathBuf,
    refreshing: Mutex<Refreshing>,
    /// Told each time a refresh gives its claim back.
    given_back: Condvar,
}

/// The stamp of the `sources.json` whose table is in (none before the
/// first), and whether a request has claimed the refresh. The lock is held
/// only to read or change these, never across a read of the file or an
/// open of a source.
struct Refreshing {
    seen: Option<Stamp>,
    claimed: bool,
}

/// How long a request that must read the file again waits between two
/// looks at whether it was stopped, while another refresh runs.
const STOP_LOOK: Duration = Duration::from_millis(20);

impl Machine {
    pub(super) fn new(workspace: PathBuf) -> Machine {
        Machine {
            workspace,
            refreshing: Mutex::new(Refreshing {
                seen: None,
                claimed: false,
            }),
            given_back: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Refreshing> {
        self.refreshing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The refresh, claimed for a file whose stamp is `stamp`: none when
    /// its table is in, or another request is refreshing, whose table the
    /// caller does without (it uses the table as it is).
    fn claim_unless_read(&self, stamp: Stamp) -> Option<Claim<'_>> {
        let mut refreshing = self.lock();
        if refreshing.claimed || refreshing.seen == Some(stamp) {
            return None;
        }
        refreshing.claimed = true;
        Some(Claim {
            machine: self,
            read: None,
        })
    }

    /// The refresh, claimed once no other request holds it, whatever the
    /// stamp: for the request that wrote the file and answers with its
    /// table. It waits for a refresh that runs, holding no lock while it
    /// does, and a stop ends the wait. Claimed, it forgets the stamp
    /// recorded, so that a refresh stopped after the write leaves the next
    /// request to read the file, even where the write left its size and
    /// time as they were.
    fn claim_when_free(&self, ctx: &Ctx) -> Result<Claim<'_>, Stop> {
        let mut refreshing = self.lock();
        while refreshing.claimed {
            ctx.check()?;
            #[cfg(test)]
            held::waits(&self.workspace);
            refreshing = self
                .given_back
                .wait_timeout(refreshing, STOP_LOOK)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        refreshing.seen = None;
        refreshing.claimed = true;
        Ok(Claim {
            machine: self,
            read: None,
        })
    }
}

/// The one refresh that runs. It is given back when dropped, on every way
/// out, a stop or a panic included, and records the stamp it read only
/// once the table it describes is in.
struct Claim<'a> {
    machine: &'a Machine,
    read: Option<Stamp>,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        let mut refreshing = self.machine.lock();
        if let Some(stamp) = self.read.take() {
            refreshing.seen = Some(stamp);
        }
        refreshing.claimed = false;
        drop(refreshing);
        self.machine.given_back.notify_all();
    }
}

/// The stamp of `sources.json` now; a request stopped says so.
fn stamp_of(ctx: &Ctx, state: &Root, rel: &Rel) -> Result<Stamp, Stop> {
    match state.stat(ctx, rel) {
        Ok(meta) => Ok(Some((meta.size, meta.modified))),
        Err(FsError::Stopped(stop)) => Err(stop),
        Err(_) => Ok(None),
    }
}

impl SourcesFile {
    /// The sources this file names, as the dispatcher reads them and
    /// `artidir doctor` reports them: `main` at the workspace folder it
    /// names, or `workspace` when it names none, then each mounted source
    /// whose id is valid, not `main`, and not seen before.
    pub(crate) fn wanted(self, workspace: &Path) -> Vec<(SourceId, PathBuf)> {
        let mut sources = vec![(
            SourceId::main(),
            self.main.unwrap_or_else(|| workspace.to_path_buf()),
        )];
        for entry in self.sources {
            let Ok(id) = SourceId::parse(&entry.id) else {
                continue;
            };
            if !id.is_main() && !sources.iter().any(|(seen, _)| *seen == id) {
                sources.push((id, entry.root));
            }
        }
        sources
    }
}

impl Dispatcher {
    /// The current source table.
    pub(crate) fn snapshot(&self) -> Sources {
        Arc::clone(&self.sources.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// When the sources come from machine state, reads `sources.json` again
    /// if its size or time changed, and swaps in the table it describes.
    ///
    /// One request refreshes at a time, by a claim, not a held lock: a
    /// request that finds the refresh claimed goes on with the table as it
    /// is, so a source whose open stands still (a volume that does not
    /// answer) holds up only the request that opens it. A request stopped
    /// on the way, or whose new table could not come in, gives the claim
    /// back with nothing recorded, and the next request reads the file
    /// again: the stamp is recorded only once the table it describes is in.
    /// The stamp is read before the file, so a file that changes while a
    /// refresh runs may be recorded with the stamp from before the change
    /// and the table from after it: the next request finds another stamp,
    /// reads the file again, and ends with its table.
    pub(crate) fn refresh(&self, ctx: &Ctx) {
        self.refresh_table(ctx, false);
    }

    /// Reads `sources.json` again now, whatever its stamp, for the request
    /// that wrote it: it waits for a refresh another request runs, then
    /// reads the file itself, so it answers with the file's table.
    fn reread(&self, ctx: &Ctx) {
        self.refresh_table(ctx, true);
    }

    fn refresh_table(&self, ctx: &Ctx, again: bool) {
        let (Some(machine), Some(state)) = (&self.machine, &self.state) else {
            return;
        };
        let rel = match Rel::parse(SOURCES) {
            Ok(rel) => rel,
            Err(_) => return,
        };
        let (mut claim, stamp) = if again {
            let Ok(claim) = machine.claim_when_free(ctx) else {
                return;
            };
            let Ok(stamp) = stamp_of(ctx, state, &rel) else {
                return;
            };
            (claim, stamp)
        } else {
            let Ok(stamp) = stamp_of(ctx, state, &rel) else {
                return;
            };
            let Some(claim) = machine.claim_unless_read(stamp) else {
                return;
            };
            (claim, stamp)
        };
        // An unreadable file keeps the default workspace and no mounts.
        let file = match prefs::load::<SourcesFile>(ctx, state, SOURCES) {
            Err(SettingsError::Store(StoreError::Fs(FsError::Stopped(_)))) => return,
            loaded => loaded
                .ok()
                .flatten()
                .map(|(file, _)| file)
                .unwrap_or_default(),
        };
        let wanted = file
            .wanted(&machine.workspace)
            .into_iter()
            .map(|(id, root)| SourceConfig {
                id: id.to_string(),
                root,
            })
            .collect();
        if self.swap(ctx, wanted).is_ok() {
            claim.read = Some(stamp);
        }
    }

    /// Replaces the source table. A source whose root changed, that is
    /// gone, or that overlaps an earlier one now ends every guest inside
    /// it, since its Refs now name other files or none, and for the same
    /// reason ends what guests elsewhere held in it — a folder bound there
    /// (`spec/capabilities.md` §5) — and its stream stops once no
    /// subscription uses it. A folder this table keeps is judged by where
    /// it lay when it opened, which is not read again. When the
    /// list the shell sees changed — a source added or gone, renamed,
    /// found available or not, or overlapping another — the shell is told
    /// (`source.changed`, `spec/api.md` §4). A request stopped while the
    /// new table opens swaps nothing: the stop would have listed a source
    /// it never opened as unavailable. Only the request that holds the
    /// refresh's claim swaps.
    fn swap(&self, ctx: &Ctx, wanted: Vec<SourceConfig>) -> Result<(), Stop> {
        let old = self.snapshot();
        let Ok(new) = open_sources(ctx, wanted, &old, self.state_placed.as_deref()) else {
            return Ok(());
        };
        // A stop holds once met, so a source that met one while it opened
        // or was judged makes this check meet it too.
        ctx.check()?;
        for source in old.iter() {
            let kept = new.iter().any(|n| {
                n.id == source.id
                    && n.path == source.path
                    && (source.root.is_none() || n.root.is_some())
            });
            if !kept {
                self.close_guests_in(&source.id);
                self.drop_source_from_guests(&source.id);
                self.index.invalidate(&source.id);
                if let Some(root) = &source.root {
                    self.watch.retire(root);
                }
            }
        }
        let listed: Vec<SourceInfo> = new.iter().map(Source::info).collect();
        let changed = old.iter().map(Source::info).ne(listed.iter().cloned());
        *self.sources.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(new);
        if changed {
            self.notices.sources_changed(listed);
        }
        Ok(())
    }

    /// Whether the sources come from machine state, where
    /// `source.setMain`, `source.mount`, and `source.unmount` change them.
    pub(crate) fn sources_from_machine(&self) -> bool {
        self.machine.is_some()
    }

    /// Whether a workspace folder was chosen — `sources.json` names one —
    /// where the sources come from machine state; none where they were
    /// given.
    pub(crate) fn workspace_chosen(&self, ctx: &Ctx) -> Option<bool> {
        let (Some(_), Some(state)) = (&self.machine, &self.state) else {
            return None;
        };
        let file = prefs::load::<SourcesFile>(ctx, state, SOURCES)
            .ok()
            .flatten();
        Some(file.is_some_and(|(file, _)| file.main.is_some()))
    }

    /// The default workspace folder, made if it is absent, for
    /// `source.setMain` without a path. Only for sources from machine state.
    pub(crate) fn default_workspace(&self, ctx: &Ctx) -> Result<PathBuf, SourcesError> {
        let Some(machine) = &self.machine else {
            return Err(SourcesError::NotMachine);
        };
        self.may_be_main(ctx, &machine.workspace)?;
        crate::fsroot::create_dir_all(ctx, &machine.workspace)
            .map_err(|_| SourcesError::Unavailable)?;
        Ok(machine.workspace.clone())
    }

    /// How the folder open at `probe` stands to machine state and to every
    /// source whose folder opens but `leave_out`, available or listed
    /// overlapping: it is, is inside, or is around machine state; it is a
    /// source's own folder or lies inside it, with the Ref it is reached at
    /// there where that source is available; it holds sources' folders; or
    /// where it lies against some cannot be told. With `inside_only`, for a
    /// folder not made yet and judged by one above it, only what holds it
    /// is judged. With `before`, only the sources listed before
    /// `leave_out` are. A source whose folder did not open when the table
    /// was built, and opens now, is judged too: the table is read again
    /// first, which opens it and judges it against the others, and ends
    /// guests as any table does. Where each folder lies is read again now, as a
    /// table that keeps a folder does not.
    fn overlap(
        &self,
        ctx: &Ctx,
        probe: &Placed,
        leave_out: Option<&SourceId>,
        inside_only: bool,
        before: bool,
    ) -> Result<Option<Overlap>, SourcesError> {
        let opens_now = self.snapshot().iter().any(|source| {
            source.placed.is_none()
                && Some(&source.id) != leave_out
                && Root::open(ctx, source.id.clone(), &source.path).is_ok()
        });
        if opens_now {
            self.reread(ctx);
        }
        let mut state_unknown = false;
        if let Some(state) = self.state_placed.as_deref() {
            let state = state.fresh(ctx);
            let lies = if inside_only {
                probe.within(ctx, &state)
            } else {
                probe.overlaps(ctx, &state)
            };
            match lies {
                Lies::Inside => return Ok(Some(Overlap::MachineState)),
                Lies::Unknown => state_unknown = true,
                Lies::Apart => {}
            }
        }
        let mut around = Vec::new();
        let mut unknown: Vec<SourceId> = Vec::new();
        for source in self.snapshot().iter() {
            if Some(&source.id) == leave_out {
                if before {
                    break;
                }
                continue;
            }
            let Some(placed) = source.placed.as_ref() else {
                continue;
            };
            let placed = &placed.fresh(ctx);
            match probe.within(ctx, placed) {
                Lies::Inside => {
                    let at = source.root.as_ref().and_then(|root| {
                        if probe.place.identity == placed.place.identity {
                            return Some(Rel::root());
                        }
                        let (here, there) = probe
                            .place
                            .path
                            .as_deref()
                            .zip(placed.place.path.as_deref())?;
                        let rel = rel_below(there, here)?;
                        root.open_dir(ctx, &rel)
                            .is_ok_and(|found| found.identity() == probe.place.identity)
                            .then_some(rel)
                    });
                    return Ok(Some(Overlap::In {
                        source: source.id.clone(),
                        at,
                    }));
                }
                Lies::Unknown => unknown.push(source.id.clone()),
                Lies::Apart => {}
            }
            if inside_only {
                continue;
            }
            match placed.within(ctx, probe) {
                Lies::Inside => around.push(source.id.clone()),
                Lies::Unknown if !unknown.contains(&source.id) => unknown.push(source.id.clone()),
                Lies::Unknown | Lies::Apart => {}
            }
        }
        if ctx.check().is_err() {
            return Err(SourcesError::Unavailable);
        }
        if !around.is_empty() {
            return Ok(Some(Overlap::Around(around)));
        }
        if !unknown.is_empty() || state_unknown {
            return Ok(Some(Overlap::Unknown {
                sources: unknown,
                machine_state: state_unknown,
            }));
        }
        Ok(None)
    }

    /// Whether `path` may become the workspace folder: refused where it is,
    /// is inside, or is around machine state or a mounted source's folder
    /// that opens, or where that cannot be told ([`Self::overlap`]). A
    /// folder not made yet is judged by the nearest folder above it that
    /// opens, which it would lie inside. Only for sources from machine
    /// state.
    pub(crate) fn may_be_main(&self, ctx: &Ctx, path: &Path) -> Result<(), SourcesError> {
        let main = SourceId::main();
        let (probe, inside_only) = match Root::open(ctx, main.clone(), path) {
            Ok(root) => (root, false),
            Err(_) => {
                let Some(root) = path
                    .ancestors()
                    .skip(1)
                    .find_map(|folder| Root::open(ctx, main.clone(), folder).ok())
                else {
                    return Ok(());
                };
                (root, true)
            }
        };
        let probe = Placed::new(ctx, Arc::new(probe));
        match self.overlap(ctx, &probe, Some(&main), inside_only, false)? {
            None => Ok(()),
            // The Ref found there is the folder above's.
            Some(Overlap::In { source, .. }) if inside_only => {
                Err(SourcesError::Overlap(Overlap::In { source, at: None }))
            }
            Some(overlap) => Err(SourcesError::Overlap(overlap)),
        }
    }

    /// Makes `path` the workspace folder: records it in `sources.json` and
    /// swaps it in (`source.setMain`). Only for sources from machine state.
    pub(crate) fn set_main(&self, ctx: &Ctx, path: &Path) -> Result<(), SourcesError> {
        let (Some(_), Some(state)) = (&self.machine, &self.state) else {
            return Err(SourcesError::NotMachine);
        };
        let id = SourceId::main();
        Root::open(ctx, id, path).map_err(|_| SourcesError::Unavailable)?;
        prefs::update(ctx, state, SOURCES, |file: &mut SourcesFile| {
            file.main = Some(path.to_path_buf());
        })
        .map_err(SourcesError::Settings)?;
        self.reread(ctx);
        Ok(())
    }

    /// Adds the folder at `path` as a mounted source named after it and
    /// returns its id (`source.mount`); a folder already a source, by
    /// whatever path, keeps its id. A folder that overlaps machine state
    /// or a source whose folder opens, or where that cannot be told, is
    /// refused before anything is written ([`Self::overlap`]). Once
    /// written, it is not stopped, and it is taken back out of
    /// `sources.json` and refused where the table then built lists it not
    /// available, or holds it not, or where, judged again by the folder
    /// that table opened, read where it lies now, against machine state and
    /// the sources before it, it would not have been mounted, as the later
    /// of two mounts at once may be. Only for sources from machine state.
    pub(crate) fn mount(&self, ctx: &Ctx, path: &Path) -> Result<SourceId, SourcesError> {
        let (Some(machine), Some(state)) = (&self.machine, &self.state) else {
            return Err(SourcesError::NotMachine);
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let base = source_id_from(&name);
        let probe = SourceId::parse(&base).map_err(|_| SourcesError::Unavailable)?;
        let probe = Root::open(ctx, probe, path).map_err(|_| SourcesError::Unavailable)?;
        let probe = Placed::new(ctx, Arc::new(probe));
        match self.overlap(ctx, &probe, None, false, false)? {
            Some(Overlap::In {
                source,
                at: Some(at),
            }) if at.is_root() => return Ok(source),
            Some(overlap) => return Err(SourcesError::Overlap(overlap)),
            None => {}
        }
        let mut id = String::new();
        let mut added = false;
        prefs::update(ctx, state, SOURCES, |file: &mut SourcesFile| {
            let workspace = file.main.as_deref().unwrap_or(&machine.workspace);
            if workspace == path {
                id = SourceId::main().to_string();
            } else if let Some(entry) = file.sources.iter().find(|s| s.root == path) {
                id = entry.id.clone();
            } else {
                id = unique_source_id(&base, |candidate| {
                    candidate == SourceId::main().to_string()
                        || file.sources.iter().any(|s| s.id == candidate)
                });
                file.sources.push(SourceEntry {
                    id: id.clone(),
                    root: path.to_path_buf(),
                });
                added = true;
            }
        })
        .map_err(SourcesError::Settings)?;
        // Written, the mount is not stopped before it answers
        // (`spec/refs-and-storage.md` §5): what follows finishes it.
        let ctx = &ctx.finishing();
        self.reread(ctx);
        let source = SourceId::parse(&id).map_err(|_| SourcesError::Unavailable)?;
        if !added {
            return Ok(source);
        }
        // The table built now holds what other mounts wrote meanwhile. It
        // lists the new source not available where it overlaps an earlier
        // one by the places the table keeps, or where its folder did not
        // open; and the new source is judged again, as the mount judged it,
        // against machine state and the sources before it in the file, read
        // again, by the folder the table opened at its path, which its Refs
        // reach. Either takes it back: of two mounts at once, the later in
        // the file is.
        let table = self.snapshot();
        let entry = table.iter().find(|s| s.id == source);
        let listed = match entry {
            Some(s) if s.machine_state => Some(Ok(Overlap::MachineState)),
            Some(s) if s.overlaps.is_some() => Some(Ok(Overlap::In {
                source: s.overlaps.clone().unwrap_or_else(SourceId::main),
                at: None,
            })),
            Some(s) if s.root.is_some() => None,
            // Not opened by its table, or not in it: not mounted as judged.
            _ => Some(Err(SourcesError::Unavailable)),
        };
        // The folder the table opened, where it lies now: a table may keep
        // a place read before (`open_sources`).
        let opened = entry
            .and_then(|s| s.placed.as_ref())
            .map(|placed| Placed::new(ctx, Arc::clone(&placed.root)));
        let found = match (
            self.overlap(
                ctx,
                opened.as_ref().unwrap_or(&probe),
                Some(&source),
                false,
                true,
            ),
            listed,
        ) {
            (Ok(None), None) => return Ok(source),
            (Ok(Some(found)), _) => Ok(found),
            (Ok(None), Some(listed)) => listed,
            (Err(error), _) => Err(error),
        };
        prefs::update(ctx, state, SOURCES, |file: &mut SourcesFile| {
            file.sources.retain(|s| !(s.id == id && s.root == path));
        })
        .map_err(SourcesError::Settings)?;
        self.reread(ctx);
        let found = found?;
        match self.overlap(ctx, &probe, None, false, false)? {
            Some(Overlap::In {
                source,
                at: Some(at),
            }) if at.is_root() => Ok(source),
            Some(overlap) => Err(SourcesError::Overlap(overlap)),
            None => Err(SourcesError::Overlap(found)),
        }
    }

    /// Removes the mounted source `id` (`source.unmount`); its guests end.
    /// The workspace stays. Only for sources from machine state.
    pub(crate) fn unmount(&self, ctx: &Ctx, id: &SourceId) -> Result<(), SourcesError> {
        let (Some(_), Some(state)) = (&self.machine, &self.state) else {
            return Err(SourcesError::NotMachine);
        };
        if id.is_main() {
            return Err(SourcesError::Workspace);
        }
        let id = id.to_string();
        let listed = prefs::load::<SourcesFile>(ctx, state, SOURCES)
            .map_err(SourcesError::Settings)?
            .is_some_and(|(file, _)| file.sources.iter().any(|s| s.id == id));
        if !listed {
            return Err(SourcesError::Unknown);
        }
        prefs::update(ctx, state, SOURCES, |file: &mut SourcesFile| {
            file.sources.retain(|s| s.id != id);
        })
        .map_err(SourcesError::Settings)?;
        self.reread(ctx);
        Ok(())
    }

    /// Seeds the workspace folder from the embedded `examples/` tree
    /// (`spec/refs-and-storage.md` §7): `source.setMain` seeds the folder
    /// it chooses, and the desktop's core helper calls this each time it
    /// starts, so a workspace is topped up with what a later version ships.
    /// Only where the sources come from machine state and a workspace
    /// folder was chosen, and only into `main` while it is available;
    /// otherwise, and when `seeds.json` does not parse, nothing is seeded
    /// and nothing else is held up. Returns the rels it published.
    pub fn seed_workspace(&self, ctx: &Ctx) -> Vec<String> {
        let Some(state) = &self.state else {
            return Vec::new();
        };
        self.refresh(ctx);
        if self.workspace_chosen(ctx) != Some(true) {
            return Vec::new();
        }
        let sources = self.snapshot();
        let main = sources.iter().find(|s| s.id.is_main());
        let Some((root, path)) = main.and_then(|m| m.root.as_deref().map(|r| (r, &m.path))) else {
            return Vec::new();
        };
        seed::seed(ctx, state, root, path, seed::SEEDS)
    }

    /// Ends every guest instance whose app or page is in `source`.
    fn close_guests_in(&self, source: &SourceId) {
        let instances: Vec<String> = self
            .guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, open)| open.app.source() == source)
            .map(|(instance, _)| instance.clone())
            .collect();
        for instance in instances {
            self.close_guest(&instance);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source's folder, opened at `rel` in the scratch, with what was
    /// read of where it lies changed by `edit`.
    fn placed(s: &crate::testing::Scratch, rel: &str, edit: impl Fn(Place) -> Place) -> Placed {
        let ctx = Ctx::background();
        let root = Arc::new(Root::open(&ctx, SourceId::main(), &s.path.join(rel)).unwrap());
        Placed {
            place: edit(Place::of(&ctx, &root)),
            root,
            held: Mutex::new(Vec::new()),
        }
    }

    /// A folder is judged by the devices and inodes of the folders above
    /// it, where the system gives no path for either: one inside another
    /// is within it, by however many folders, and two apart overlap not.
    #[test]
    fn a_folder_is_judged_by_the_folders_above_it_where_no_path_is_given() {
        let s = crate::testing::Scratch::new();
        s.dir("outer/a/b");
        s.dir("beside");
        let ctx = Ctx::background();
        // A volume mounted at `/`, where no firmlink names a folder.
        let place = |rel: &str| {
            placed(&s, rel, |place| Place {
                path: None,
                unlinked: None,
                volume: Some(b"/".to_vec()),
                ..place
            })
        };
        let (outer, inner, beside) = (place("outer"), place("outer/a/b"), place("beside"));
        assert_eq!(inner.within(&ctx, &outer), Lies::Inside);
        assert_eq!(inner.overlaps(&ctx, &outer), Lies::Inside);
        assert_eq!(outer.overlaps(&ctx, &inner), Lies::Inside);
        assert_eq!(outer.within(&ctx, &inner), Lies::Apart);
        assert_eq!(beside.overlaps(&ctx, &outer), Lies::Apart);
        assert_eq!(beside.overlaps(&ctx, &inner), Lies::Apart);
        assert_eq!(
            place("outer/a/b").within(&ctx, &inner),
            Lies::Inside,
            "one folder"
        );
    }

    /// A folder the system names elsewhere, as macOS names the data
    /// volume's folders by their firmlinks, and whose folders above do not
    /// lead through the folder that holds it, is found by the names below
    /// that folder, never by a folder of the same names that is another.
    #[test]
    fn a_folder_named_elsewhere_is_found_by_the_names_below_the_folder_that_holds_it() {
        let s = crate::testing::Scratch::new();
        s.dir("outer/x/y");
        s.dir("beside");
        s.dir("decoy/x/y");
        let ctx = Ctx::background();
        let named_elsewhere = placed(&s, "outer/x/y", |place| Place {
            above: Vec::new(),
            whole: true,
            path: Some(b"/elsewhere/x/y".to_vec()),
            unlinked: None,
            volume: Some(b"/".to_vec()),
            ..place
        });
        let (outer, beside, decoy) = (
            placed(&s, "outer", |place| place),
            placed(&s, "beside", |place| place),
            placed(&s, "decoy", |place| place),
        );
        assert_eq!(named_elsewhere.within(&ctx, &outer), Lies::Inside);
        assert_eq!(outer.overlaps(&ctx, &named_elsewhere), Lies::Inside);
        assert_eq!(named_elsewhere.within(&ctx, &beside), Lies::Apart);
        assert_eq!(
            named_elsewhere.within(&ctx, &decoy),
            Lies::Apart,
            "another folder"
        );
        assert_eq!(
            outer.held().len(),
            1,
            "what is found is kept with the folder"
        );
    }

    /// On macOS the data volume's folder holds the folders the system
    /// names by their firmlinks, whose `..` and paths never lead through
    /// it: the scratch, under `/private/var`, is found inside it by its
    /// names below it, and the folder of the same names that is not the
    /// data volume's is another.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_data_volume_holds_the_folders_its_firmlinks_name() {
        let data = std::path::Path::new("/System/Volumes/Data");
        let s = crate::testing::Scratch::new();
        s.dir("inner");
        let real = std::fs::canonicalize(s.path.join("inner")).unwrap();
        let Ok(rest) = real.strip_prefix("/") else {
            return;
        };
        if !data.join(rest).is_dir() || real.starts_with(data) {
            return;
        }
        let ctx = Ctx::background();
        let open = |path: &std::path::Path| {
            let root = Arc::new(Root::open(&ctx, SourceId::main(), path).unwrap());
            Placed::new(&ctx, root)
        };
        let (volume, inner) = (open(data), open(&s.path.join("inner")));
        let joined = Place {
            unlinked: None,
            ..inner.place.clone()
        };
        assert!(
            joined.within(&volume.place),
            "the path joined below the volume's folder finds it"
        );
        let kept = Place {
            volume: None,
            ..joined
        };
        assert!(
            !kept.within(&volume.place),
            "neither the walk nor the path the system keeps finds it"
        );
        assert_eq!(volume.holds_by_names(&ctx, &kept), Lies::Inside);
        assert_eq!(inner.within(&ctx, &volume), Lies::Inside);
        assert_eq!(volume.overlaps(&ctx, &inner), Lies::Inside);
        assert_eq!(volume.within(&ctx, &inner), Lies::Apart);
        // The folders above the data volume's hold it too, by the path with
        // no firmlink in it, and by its names.
        for above in ["/System/Volumes", "/System"] {
            let above = open(std::path::Path::new(above));
            assert_eq!(inner.within(&ctx, &above), Lies::Inside);
            assert_eq!(above.overlaps(&ctx, &inner), Lies::Inside);
            assert_eq!(above.holds_by_names(&ctx, &inner.place), Lies::Inside);
        }
    }

    /// On macOS a volume mounted in a folder the system names by a firmlink
    /// (`/Volumes/X`) lies in `/System` and `/System/Volumes`, though its
    /// path and its `..` lead elsewhere: its path with no firmlink in it
    /// finds it, and without that path it cannot be told. Looked for where
    /// such a volume opens.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_volume_mounted_in_a_firmlinked_folder_lies_in_the_system_folders() {
        let ctx = Ctx::background();
        let open = |path: &std::path::Path| {
            let root = Root::open(&ctx, SourceId::main(), path).ok()?;
            Some(Placed::new(&ctx, Arc::new(root)))
        };
        let simulators = std::fs::read_dir("/Library/Developer/CoreSimulator/Volumes")
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()));
        let mounted = std::iter::once(std::path::PathBuf::from("/Volumes/Recovery"))
            .chain(simulators)
            .filter_map(|path| open(&path))
            .find(|placed| {
                placed.place.volume.as_deref() == placed.place.path.as_deref()
                    && placed.place.path.as_deref() != placed.place.unlinked.as_deref()
            });
        let Some(mounted) = mounted else {
            return;
        };
        for name in ["/System/Volumes", "/System"] {
            let above = open(std::path::Path::new(name)).unwrap();
            assert_eq!(mounted.within(&ctx, &above), Lies::Inside, "{name}");
            assert_eq!(above.overlaps(&ctx, &mounted), Lies::Inside, "{name}");
            let kept = Placed {
                place: Place {
                    unlinked: None,
                    ..mounted.place.clone()
                },
                root: Arc::clone(&mounted.root),
                held: Mutex::new(Vec::new()),
            };
            assert_eq!(kept.within(&ctx, &above), Lies::Unknown, "{name}");
        }
    }

    /// Where the walk by `..` ends before the top and the system gives no
    /// path, what holds a folder cannot be told; a walk that reaches the
    /// top tells it alone.
    #[test]
    fn a_folder_whose_walk_ends_early_and_that_has_no_path_cannot_be_told() {
        let s = crate::testing::Scratch::new();
        s.dir("outer/x/y");
        s.dir("beside");
        let ctx = Ctx::background();
        let lost = placed(&s, "outer/x/y", |place| Place {
            above: Vec::new(),
            whole: false,
            path: None,
            unlinked: None,
            ..place
        });
        let walked = placed(&s, "outer/x/y", |place| Place {
            path: None,
            unlinked: None,
            volume: Some(b"/".to_vec()),
            ..place
        });
        let (outer, beside) = (
            placed(&s, "outer", |place| place),
            placed(&s, "beside", |place| place),
        );
        assert_eq!(lost.within(&ctx, &beside), Lies::Unknown);
        assert_eq!(lost.within(&ctx, &outer), Lies::Unknown);
        assert_eq!(beside.overlaps(&ctx, &lost), Lies::Unknown);
        assert_eq!(lost.within(&ctx, &walked), Lies::Inside, "one folder");
        assert_eq!(walked.within(&ctx, &beside), Lies::Apart);
        assert_eq!(walked.within(&ctx, &outer), Lies::Inside);
        // Where firmlinks name folders, a walk that reached the top tells
        // nothing of a folder on a volume mounted below `/`, or on one the
        // system does not name, without a path with no firmlink in it,
        // unless the path it keeps, joined below its volume's folder, leads
        // to it, as a folder of the data volume's does; a path that starts
        // at its volume's folder, as a volume's mounted in a firmlinked
        // folder does, leads nowhere else. On iOS the path it keeps tells
        // it alone, and without one nothing does.
        let at_outer = outer.place.path.clone();
        let data = Some(b"/System/Volumes/Data".to_vec());
        for (kept, volume, firmlinked) in [
            (true, data.clone(), Lies::Apart),
            (true, at_outer, Lies::Unknown),
            (true, None, Lies::Unknown),
            (false, data, Lies::Unknown),
        ] {
            let named = placed(&s, "outer/x/y", |place| Place {
                path: place.path.clone().filter(|_| kept),
                unlinked: None,
                volume: volume.clone(),
                ..place
            });
            let expected = match (FIRMLINKS, BY_PATH) {
                (true, _) => firmlinked,
                (_, true) if !kept => Lies::Unknown,
                _ => Lies::Apart,
            };
            assert_eq!(named.within(&ctx, &beside), expected, "{kept} {volume:?}");
        }
    }

    /// Names deeper than `ABOVE_MAX` are not followed, and what holds such
    /// a folder cannot be told by them.
    #[test]
    fn names_deeper_than_the_bound_cannot_be_told() {
        let s = crate::testing::Scratch::new();
        s.dir("deep");
        s.dir("beside");
        let ctx = Ctx::background();
        let deep = placed(&s, "deep", |place| Place {
            above: Vec::new(),
            whole: false,
            path: Some(b"/a".repeat(ABOVE_MAX + 4)),
            unlinked: None,
            ..place
        });
        let beside = placed(&s, "beside", |place| place);
        assert_eq!(deep.within(&ctx, &beside), Lies::Unknown);
    }

    /// The refresh's claim is given back on every way out, a panic
    /// included, and records its stamp only when told; one request holds
    /// it at a time.
    #[test]
    fn a_claim_is_given_back_on_every_way_out() {
        let machine = Machine::new(PathBuf::from("unused"));
        let stamp: Stamp = Some((1, None));
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _claim = machine.claim_unless_read(stamp);
            panic!("a refresh that panics");
        }));
        assert!(panicked.is_err());
        let mut claim = machine.claim_unless_read(stamp).expect("given back");
        assert!(machine.claim_unless_read(stamp).is_none(), "one at a time");
        claim.read = Some(stamp);
        drop(claim);
        assert!(
            machine.claim_unless_read(stamp).is_none(),
            "the stamp is recorded"
        );
        assert!(
            machine.claim_unless_read(Some((2, None))).is_some(),
            "another stamp is read"
        );
    }

    /// A refresh of the request that wrote the file, stopped before its
    /// table is in, leaves the next request to read the file, though its
    /// stamp is the one recorded before the write.
    #[test]
    fn a_reread_stopped_leaves_the_file_to_be_read() {
        let machine = Machine::new(PathBuf::from("unused"));
        let stamp: Stamp = Some((1, None));
        let mut claim = machine.claim_unless_read(stamp).expect("free");
        claim.read = Some(stamp);
        drop(claim);
        let stopped = machine.claim_when_free(&Ctx::background()).expect("free");
        drop(stopped);
        assert!(
            machine.claim_unless_read(stamp).is_some(),
            "the file is read again"
        );
    }
}

/// A seam for tests: an open of a source's folder that a test holds waits
/// until the test lets it go, as an open on a volume that does not answer
/// stands still.
#[cfg(test)]
pub(crate) mod held {
    use std::path::{Path, PathBuf};
    use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    struct Hold {
        path: PathBuf,
        reached: bool,
    }

    static HOLDS: Mutex<Vec<Hold>> = Mutex::new(Vec::new());
    static MOVED: Condvar = Condvar::new();

    fn holds() -> MutexGuard<'static, Vec<Hold>> {
        HOLDS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds every open of the folder at `path` until it is let go: the
    /// hold ends when the value returned is dropped.
    pub(crate) fn hold(path: &Path) -> Holding {
        holds().push(Hold {
            path: path.to_path_buf(),
            reached: false,
        });
        Holding(path.to_path_buf())
    }

    pub(crate) struct Holding(PathBuf);

    impl Holding {
        /// Whether an open of the folder reached the hold within ten
        /// seconds.
        pub(crate) fn reached(&self) -> bool {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut holds = holds();
            loop {
                if holds.iter().any(|h| h.path == self.0 && h.reached) {
                    return true;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                holds = MOVED
                    .wait_timeout(holds, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }

    impl Drop for Holding {
        fn drop(&mut self) {
            holds().retain(|h| h.path != self.0);
            MOVED.notify_all();
        }
    }

    static WAITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    /// Marks that a request of the dispatcher whose workspace folder is
    /// `workspace` waits for another's refresh.
    pub(super) fn waits(workspace: &Path) {
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        if !waiting.iter().any(|w| w == workspace) {
            waiting.push(workspace.to_path_buf());
            MOVED.notify_all();
        }
    }

    /// Whether a request of the dispatcher whose workspace folder is
    /// `workspace` waited for another's refresh within ten seconds.
    pub(crate) fn waited(workspace: &Path) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if WAITING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|w| w == workspace)
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// Waits while a test holds the open of the folder at `path`.
    pub(super) fn at(path: &Path) {
        let mut holds = holds();
        loop {
            match holds.iter_mut().find(|h| h.path == path) {
                None => return,
                Some(hold) if !hold.reached => {
                    hold.reached = true;
                    MOVED.notify_all();
                }
                Some(_) => {}
            }
            holds = MOVED.wait(holds).unwrap_or_else(PoisonError::into_inner);
        }
    }
}
