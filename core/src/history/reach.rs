//! The moment history's records begin (decision 49,
//! `spec/refs-and-storage.md` §8): before it, a record may be gone, so a
//! past before it is never guessed. History keeps it for all, for each
//! Ref whose older records `HistoryMaxVersions` cut, and for each source
//! whose records a moved folder put out of reach. A moment is kept before
//! the records it stands for go, and is never earlier than they were. The
//! past of a source begins, too, no earlier than history's first record of
//! it under its folder: before that, history was not recording it there.
//!
//! With each moment, history keeps which runs lost records on which Ref,
//! while it holds any record of the run, so an undo of a run never takes a
//! state the run left part way for the state before it
//! (`spec/refs-and-storage.md` §8).

use super::{
    ACTIVITY, FILE_MODE, Found, History, is_record_name, marks, named_run, read_found_all,
    record_ms, ref_mark, run_mark,
};
use crate::clock::unix_ms;
use crate::ctx::Ctx;
use crate::fsroot::{Durability, FsError, OpenDir};
use crate::limits::Limit;
use crate::refs::{Ref, Rel, SourceId};
use crate::store::{Revision, Temp, read_bounded};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// The moment for all: the newest record age or `HistoryMaxRecords` took.
pub(super) const BEGINS: &str = "begins";
/// A file for each Ref whose older records `HistoryMaxVersions` took.
pub(super) const CUTS: &str = "cuts";
/// A file for each source: the newest record made under a folder that is
/// not its folder now, the oldest made under its folder, and how far the
/// activity was read for it.
const MOVES: &str = "moves";
/// The time of the last prune that kept its moments, left just before
/// `pruned`: a `pruned` later than it is a prune by a process that keeps
/// none, an older core's.
pub(super) const PRUNED_KEPT: &str = "pruned-kept";
/// The largest moment file written and read back: one that would be
/// larger is not kept, and the records it would stand for stay.
const MOMENT: Limit = Limit::new("HistoryMomentMaxBytes", 2 * 1024 * 1024);
/// The most (run, Ref) pairs the moment for all names: past them, each of
/// their runs counts as one that lost records on every Ref.
const PAIRS_MAX: usize = 16_384;
/// How far before where it stopped a look for moved records reads again:
/// a record is named for its change's time and published a moment later.
const LOOK_AGAIN_MS: u64 = 60_000;

/// The moment from which history holds every write: a past at or after it
/// is read from what history kept, one before it is refused. No moment:
/// nothing was ever put out of reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Reach(Option<u64>);

impl Reach {
    /// The moment, in milliseconds since the epoch.
    pub(crate) fn moment(self) -> Option<u64> {
        self.0
    }

    /// Whether history holds every write after `at`, a time in
    /// milliseconds since the epoch.
    pub(crate) fn holds(self, at: u64) -> bool {
        self.0.is_none_or(|moment| at >= moment)
    }
}

/// What history holds of the runs that lost records to age or
/// `HistoryMaxRecords`: the (run, Ref) pairs and the runs, or none when
/// any run may have.
pub(crate) struct Losses {
    all: Option<(BTreeSet<String>, BTreeSet<String>)>,
}

impl Losses {
    /// Whether the run `run` lost a record on `target`, written under
    /// `root`, that history no longer holds: when that cannot be read, it
    /// may have.
    pub(crate) fn taken(
        &self,
        history: &History,
        ctx: &Ctx,
        root: &Path,
        target: &Ref,
        run: &str,
    ) -> bool {
        let run = run_mark(run);
        let by_all = self.all.as_ref().is_none_or(|(pairs, runs)| {
            runs.contains(&run) || pairs.contains(&pair(&run, &ref_mark(&target.to_string())))
        });
        by_all
            || match history.read_cut(ctx, root, target) {
                Ok(cut) => cut.is_some_and(|cut| cut.runs.contains(&run)),
                Err(()) => true,
            }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Begins {
    version: u32,
    #[serde(default)]
    moment: Option<u64>,
    /// Each run that lost a record on a Ref to age or `HistoryMaxRecords`:
    /// `<run mark>/<Ref mark>`.
    #[serde(default)]
    taken: BTreeSet<String>,
    /// Each run that may have lost a record on any Ref.
    #[serde(default)]
    runs: BTreeSet<String>,
}

/// What history holds of the moment for all.
enum Begun {
    /// The moment kept, or none.
    Kept(Begins),
    /// None kept: the last prune's time stands for it, and no record of a
    /// run was taken, since no process before it named runs.
    Pruned(Option<u64>),
    /// One kept that cannot be read: the moment to hold instead, and any
    /// run may have lost records.
    Unknown(u64),
}

#[derive(Debug, Serialize, Deserialize)]
struct Cut {
    version: u32,
    root: String,
    #[serde(rename = "ref")]
    target: String,
    moment: u64,
    /// The marks of the runs whose records on the Ref were cut.
    #[serde(default)]
    runs: BTreeSet<String>,
}

/// What a prune is about to cut of one Ref under one root: its newest
/// record that goes, and the marks of the runs whose records go.
#[derive(Debug, Default)]
pub(super) struct Taken {
    pub(super) newest: u64,
    pub(super) runs: BTreeSet<String>,
}

/// A run's mark and a Ref's, as one pair.
fn pair(run: &str, target: &str) -> String {
    format!("{run}/{target}")
}

/// The run's mark in a pair.
fn run_of(pair: &str) -> &str {
    pair.split_once('/').map_or(pair, |(run, _)| run)
}

/// The runs of the records a prune leaves: what history keeps of a run's
/// lost records lasts while it holds a record of the run, so a run that
/// goes on writing is still known to have lost them. A run is named only
/// once a record of it was listed, so the runs kept are never more than
/// the records history holds.
#[derive(Debug, Default)]
pub(super) struct Live {
    /// The marks of the runs the records name.
    runs: HashSet<String>,
    /// Each record's time and run mark.
    times: Vec<(u64, String)>,
    /// Whether the listing held every record: when it did not, a run it
    /// does not name may still have one, and nothing kept is dropped.
    whole: bool,
}

impl Live {
    /// The runs the records named `names` name, from a listing that held
    /// every record when `whole`.
    pub(super) fn of<'a>(names: impl IntoIterator<Item = &'a str>, whole: bool) -> Live {
        let mut live = Live {
            whole,
            ..Live::default()
        };
        for name in names {
            if let (Some(_), Some(run)) = (marks(name), named_run(name)) {
                live.runs.insert(run.to_owned());
                live.times
                    .extend(record_ms(name).map(|ms| (ms, run.to_owned())));
            }
        }
        live
    }

    /// The (run, Ref) pair a record's name bears: none when it names no
    /// run.
    pub(super) fn pair(name: &str) -> Option<String> {
        let (mark, _) = marks(name)?;
        Some(pair(named_run(name)?, mark))
    }

    /// Whether history may hold a record of the run `run`.
    fn holds(&self, run: &str) -> bool {
        !self.whole || self.runs.contains(run)
    }

    /// Keeps of `runs` those history may still hold a record of, then adds
    /// `fresh`, the runs a prune names now, which a record published since
    /// it listed may name.
    fn keep(&self, runs: &mut BTreeSet<String>, fresh: BTreeSet<String>) {
        runs.retain(|run| self.holds(run));
        runs.extend(fresh);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Moved {
    version: u32,
    source: String,
    root: String,
    #[serde(default)]
    moved: Option<u64>,
    /// The oldest record of the source made under `root`.
    #[serde(default)]
    began: Option<u64>,
    upto: u64,
}

/// The most sources under a folder whose looks a process remembers: past
/// them it forgets them all and looks again.
const LOOKS_MAX: usize = 256;

/// What this process's looks learned, by the name of a source's moves
/// file, and only from looks that read every record they listed: it
/// writes nothing, and spares a read of the past the records a look
/// already read, as the moves file spares the opener's.
#[derive(Debug, Default)]
pub(crate) struct Looks(std::sync::Mutex<HashMap<String, Moved>>);

impl Looks {
    fn get(&self, name: &str) -> Option<Moved> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(name)
            .cloned()
    }

    fn put(&self, name: String, moved: Moved) {
        let mut looks = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if looks.len() >= LOOKS_MAX && !looks.contains_key(&name) {
            looks.clear();
        }
        looks.insert(name, moved);
    }
}

/// What a look over the activity found of one source under its folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Look {
    /// The newest record made under another folder of the source.
    moved: Option<u64>,
    /// The oldest record made under its folder.
    began: Option<u64>,
}

/// A small file of history read: none when it is absent, an error when it
/// is there and cannot be read.
fn read_small(ctx: &Ctx, dir: &OpenDir, name: &str) -> Result<Option<Vec<u8>>, FsError> {
    let open = match dir.open_file(ctx, name) {
        Ok(open) => open,
        Err(FsError::NotFound) => return Ok(None),
        Err(error) => return Err(error),
    };
    read_bounded(ctx, &open, MOMENT)
        .map(Some)
        .map_err(|_| FsError::InvalidName)
}

/// The name of the file kept for `parts`: their SHA-256, in hex.
fn key(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    Revision::from_digest(&hasher.finalize()).hex().to_owned()
}

impl History {
    /// How far back history holds every write of `source`, whose folder is
    /// `root` now: the moment for all, or the newest record made under
    /// another folder of `source`, whichever is later.
    pub(crate) fn reach(
        &self,
        ctx: &Ctx,
        source: &SourceId,
        root: &Path,
    ) -> Result<Reach, FsError> {
        let all = self.moment_for_all(ctx);
        let look = self.look(ctx, source, root, true)?;
        Ok(Reach(all.max(look.moved)))
    }

    /// How far back the past of `source`, whose folder is `root` now, is
    /// held (`spec/refs-and-storage.md` §8): its reach, or the oldest record history holds
    /// of it under that folder, whichever is later; no moment at all while
    /// it holds none, since history was not recording it there before
    /// then. Read once the records a read stands on were read: a prune
    /// keeps its moment before it takes the records it stands for. What
    /// the look learns is kept for the next only when `keep`: a read of a
    /// guest of the past writes nothing.
    pub(crate) fn past_reach(
        &self,
        ctx: &Ctx,
        source: &SourceId,
        root: &Path,
        keep: bool,
    ) -> Result<Reach, FsError> {
        let all = self.moment_for_all(ctx);
        let look = self.look(ctx, source, root, keep)?;
        let began = look.began.unwrap_or(u64::MAX);
        Ok(Reach(all.max(look.moved).max(Some(began))))
    }

    /// How far back history holds every write of `target`: its source's
    /// reach, or the newest of its records `HistoryMaxVersions` took,
    /// whichever is later.
    #[cfg(test)]
    pub(crate) fn reach_of(&self, ctx: &Ctx, target: &Ref, root: &Path) -> Result<Reach, FsError> {
        let reach = self.reach(ctx, target.source(), root)?;
        Ok(self.reach_within(ctx, reach, target, root))
    }

    /// `target`'s reach, given `source`, its source's.
    pub(crate) fn reach_within(
        &self,
        ctx: &Ctx,
        source: Reach,
        target: &Ref,
        root: &Path,
    ) -> Reach {
        Reach(source.0.max(self.cut(ctx, root, target)))
    }

    /// The newest record of `source` made under a folder that is not
    /// `root`, and the oldest made under `root`, read from where the last
    /// look stopped, which is kept when `keep`.
    fn look(&self, ctx: &Ctx, source: &SourceId, root: &Path, keep: bool) -> Result<Look, FsError> {
        let root = root.to_string_lossy().into_owned();
        let id = source.to_string();
        let name = key(&[&id]);
        let ours = |m: &Moved| m.version == 2 && m.source == id && m.root == root;
        let on_disk = self
            .folder(ctx, MOVES)
            .ok()
            .and_then(|dir| read_small(ctx, &dir, &name).ok().flatten())
            .and_then(|bytes| serde_json::from_slice::<Moved>(&bytes).ok())
            .filter(ours);
        // What this process learned, or what the moves file keeps,
        // whichever looked further.
        let kept = [self.looks.get(&name).filter(ours), on_disk.clone()]
            .into_iter()
            .flatten()
            .max_by_key(|m| m.upto);
        let (from, mut look) = match &kept {
            Some(kept) => (
                Some(kept.upto.saturating_sub(LOOK_AGAIN_MS)),
                Look {
                    moved: kept.moved,
                    began: kept.began,
                },
            ),
            None => (None, Look::default()),
        };
        let (dir, listed) = self.files(ctx, ACTIVITY, false)?;
        let names: Vec<String> = listed
            .into_iter()
            .map(|entry| entry.name)
            .filter(|name| is_record_name(name))
            .filter(|name| from.is_none_or(|from| record_ms(name).is_some_and(|ms| ms >= from)))
            .collect();
        let upto = names
            .iter()
            .filter_map(|name| record_ms(name))
            .max()
            .max(kept.as_ref().map(|kept| kept.upto))
            .unwrap_or(0);
        // A record that cannot be read fails the look, and nothing is
        // kept; one that is not a record may have been one made under
        // another folder, at the time its name gives.
        for named in read_found_all(ctx, dir, names) {
            let (name, found) = named?;
            let record = match found {
                Found::Record(record) => record,
                Found::Malformed => {
                    look.moved = look.moved.max(record_ms(&name));
                    continue;
                }
            };
            let Ok(target) = Ref::parse(&record.target) else {
                look.moved = look.moved.max(Some(record.at));
                continue;
            };
            if target.source() != source {
                continue;
            }
            if record.root == root {
                look.began = Some(look.began.map_or(record.at, |began| began.min(record.at)));
            } else {
                look.moved = look.moved.max(Some(record.at));
            }
        }
        let unchanged = on_disk.as_ref().is_some_and(|kept| {
            kept.upto == upto && kept.moved == look.moved && kept.began == look.began
        });
        let marker = Moved {
            version: 2,
            source: id,
            root,
            moved: look.moved,
            began: look.began,
            upto,
        };
        if keep
            && !unchanged
            && let Ok(bytes) = serde_json::to_vec(&marker)
        {
            // Kept to spare the next look; one not kept is read again.
            let _ = self.put(ctx, Some(MOVES), &name, &bytes);
        }
        self.looks.put(name, marker);
        Ok(look)
    }
}

impl History {
    /// The moment a cut kept for `target` under `root`; when it is there and
    /// cannot be read, a moment no earlier than it.
    pub(super) fn cut(&self, ctx: &Ctx, root: &Path, target: &Ref) -> Option<u64> {
        match self.read_cut(ctx, root, target) {
            Ok(cut) => cut.map(|cut| cut.moment),
            Err(()) => Some(self.unknown(ctx)),
        }
    }

    /// The cut kept for `target` under `root`: none when there is none, an
    /// error when one may be there and cannot be read.
    fn read_cut(&self, ctx: &Ctx, root: &Path, target: &Ref) -> Result<Option<Cut>, ()> {
        let root = root.to_string_lossy();
        let target = target.to_string();
        let dir = match self.folder(ctx, CUTS) {
            Ok(dir) => dir,
            Err(FsError::NotFound) => return Ok(None),
            Err(_) => return Err(()),
        };
        match read_small(ctx, &dir, &key(&[&root, &target])) {
            Ok(None) => Ok(None),
            Ok(Some(bytes)) => match serde_json::from_slice::<Cut>(&bytes) {
                Ok(cut) if cut.version == 1 && cut.root == root && cut.target == target => {
                    Ok(Some(cut))
                }
                _ => Err(()),
            },
            Err(_) => Err(()),
        }
    }

    /// What history holds of the runs that lost records, read once for
    /// many files.
    pub(crate) fn losses(&self, ctx: &Ctx) -> Losses {
        let all = if self.foreign(ctx).is_some() {
            // Until a prune of this core keeps what an older core's prune
            // took, any run may have lost records.
            None
        } else {
            match self.begins(ctx) {
                Begun::Kept(begins) => Some((begins.taken, begins.runs)),
                // No process before the moment was kept named runs.
                Begun::Pruned(_) => Some((BTreeSet::new(), BTreeSet::new())),
                Begun::Unknown(_) => None,
            }
        };
        Losses { all }
    }

    /// The moment for all: none when no prune took a record, and, before
    /// history kept it, the time of the last prune. When it cannot be read,
    /// the time of the last prune, or now: never earlier than it was.
    /// A prune by an older core, which keeps no moment, holds it from that
    /// prune's time.
    pub(super) fn moment_for_all(&self, ctx: &Ctx) -> Option<u64> {
        let kept = match self.begins(ctx) {
            Begun::Kept(begins) => begins.moment,
            Begun::Pruned(moment) => moment,
            Begun::Unknown(moment) => Some(moment),
        };
        kept.max(self.foreign(ctx))
    }

    /// The time of the last prune when no prune that kept its moments left
    /// one as late: a prune by a process that keeps none.
    fn foreign(&self, ctx: &Ctx) -> Option<u64> {
        let pruned = unix_ms(self.last_pruned(ctx)?);
        let kept = self
            .root
            .open_dir(ctx, &Rel::root())
            .ok()
            .and_then(|top| read_small(ctx, &top, PRUNED_KEPT).ok().flatten())
            .and_then(|bytes| std::str::from_utf8(&bytes).ok()?.trim().parse::<u64>().ok());
        kept.is_none_or(|kept| pruned > kept).then_some(pruned)
    }

    /// What history holds of the moment for all.
    fn begins(&self, ctx: &Ctx) -> Begun {
        let Ok(top) = self.root.open_dir(ctx, &Rel::root()) else {
            return Begun::Unknown(self.unknown(ctx));
        };
        match read_small(ctx, &top, BEGINS) {
            Ok(None) => Begun::Pruned(self.last_pruned(ctx).map(unix_ms)),
            Ok(Some(bytes)) => match serde_json::from_slice::<Begins>(&bytes) {
                Ok(begins) if begins.version == 1 => Begun::Kept(begins),
                _ => Begun::Unknown(self.unknown(ctx)),
            },
            Err(_) => Begun::Unknown(self.unknown(ctx)),
        }
    }

    /// The moment to hold when a kept one cannot be read: the last prune's
    /// time, or now.
    fn unknown(&self, ctx: &Ctx) -> u64 {
        unix_ms(self.last_pruned(ctx).unwrap_or_else(|| self.clock.now()))
    }

    /// Keeps the moment for all, no earlier than it was, than an older
    /// core's prune, or than `newest`, the newest record a prune is about
    /// to take; with it the (run, Ref) pairs of the records it takes,
    /// `gone`, and what it knew before, while `live`, the records it
    /// listed, name their runs. What it cannot know names whole runs: every
    /// run `live` names, when what was kept cannot be read; each with a
    /// record from before an older core's prune, when one pruned; and,
    /// past `PAIRS_MAX` pairs, each of their runs. The moment kept, or none
    /// when it could not be kept.
    pub(super) fn keep_moment(
        &self,
        ctx: &Ctx,
        newest: Option<u64>,
        gone: &BTreeSet<String>,
        live: &Live,
    ) -> Option<Option<u64>> {
        let foreign = self.foreign(ctx);
        let begun = self.begins(ctx);
        let unknown = matches!(begun, Begun::Unknown(_));
        let (was, kept) = match begun {
            Begun::Kept(begins) => (begins.moment, Some(begins)),
            // Before history kept it, the last prune's time stands for it,
            // and the prune about to end moves that time.
            Begun::Pruned(moment) => (moment, None),
            Begun::Unknown(moment) => (Some(moment), None),
        };
        let mut next = Begins {
            version: 1,
            moment: was.max(foreign).max(newest),
            taken: BTreeSet::new(),
            runs: BTreeSet::new(),
        };
        if let Some(kept) = &kept {
            next.taken.clone_from(&kept.taken);
            next.runs.clone_from(&kept.runs);
        }
        next.taken.retain(|pair| live.holds(run_of(pair)));
        next.taken.extend(gone.iter().cloned());
        let mut fresh = BTreeSet::new();
        if unknown {
            fresh.extend(live.runs.iter().cloned());
        }
        if let Some(foreign) = foreign {
            let before = live.times.iter().filter(|(ms, _)| *ms <= foreign);
            fresh.extend(before.map(|(_, run)| run.clone()));
        }
        if next.taken.len() > PAIRS_MAX {
            fresh.extend(next.taken.iter().map(|pair| run_of(pair).to_owned()));
            next.taken.clear();
        }
        live.keep(&mut next.runs, fresh);
        if kept.as_ref() == Some(&next) {
            return Some(next.moment);
        }
        let bytes = serde_json::to_vec(&next).ok()?;
        self.put(ctx, None, BEGINS, &bytes).then_some(next.moment)
    }

    /// Keeps, for each Ref under its root, the newest of its records a
    /// prune is about to take, no earlier than a moment kept for it
    /// before; false when one could not be kept.
    pub(super) fn keep_cuts(
        &self,
        ctx: &Ctx,
        cuts: &HashMap<(String, String), Taken>,
        live: &Live,
    ) -> bool {
        cuts.iter().all(|((root, target), taken)| {
            let Ok(target_ref) = Ref::parse(target) else {
                return false;
            };
            let read = self.read_cut(ctx, Path::new(root), &target_ref);
            let (was, mut runs, mut fresh) = match read {
                Ok(Some(cut)) => (Some(cut.moment), cut.runs, BTreeSet::new()),
                Ok(None) => (None, BTreeSet::new(), BTreeSet::new()),
                Err(()) => (
                    Some(self.unknown(ctx)),
                    BTreeSet::new(),
                    live.runs.iter().cloned().collect(),
                ),
            };
            fresh.extend(taken.runs.iter().cloned());
            live.keep(&mut runs, fresh);
            let cut = Cut {
                version: 1,
                root: root.clone(),
                target: target.clone(),
                moment: was.max(Some(taken.newest)).unwrap_or(taken.newest),
                runs,
            };
            serde_json::to_vec(&cut)
                .is_ok_and(|bytes| self.put(ctx, Some(CUTS), &key(&[root, target]), &bytes))
        })
    }

    /// Drops each cut the moment for all has passed, which now stands for
    /// it, once history holds no record of a run it names: `live`, the
    /// records the prune listed. When the listing was not whole, none goes.
    pub(super) fn drop_passed_cuts(&self, ctx: &Ctx, moment: Option<u64>, live: &Live) {
        let Some(moment) = moment.filter(|_| live.whole) else {
            return;
        };
        let Ok((dir, listed)) = self.files(ctx, CUTS, false) else {
            return;
        };
        for entry in listed {
            let passed = read_small(ctx, &dir, &entry.name)
                .ok()
                .flatten()
                .and_then(|bytes| serde_json::from_slice::<Cut>(&bytes).ok())
                .is_some_and(|cut| cut.moment <= moment && !cut.runs.iter().any(|r| live.holds(r)));
            if passed {
                let _ = dir.remove_file(ctx, &entry.name);
            }
        }
    }

    /// Keeps the moment for all where history has none yet: none on a new
    /// history, and the last prune's time on one pruned before it kept
    /// the moment. It never replaces one a prune kept meanwhile, and one
    /// not kept here is kept by the next prune, so a write's own prune has
    /// nothing to keep while nothing goes.
    pub(super) fn begin(&self, ctx: &Ctx) {
        let Begun::Pruned(moment) = self.begins(ctx) else {
            return;
        };
        let begins = Begins {
            version: 1,
            moment,
            taken: BTreeSet::new(),
            runs: BTreeSet::new(),
        };
        let Ok(bytes) = serde_json::to_vec(&begins) else {
            return;
        };
        let Ok(top) = self.root.open_dir(ctx, &Rel::root()) else {
            return;
        };
        let Ok(temp) = Temp::write(ctx, &top, &bytes, FILE_MODE, Some(Durability::Ordered)) else {
            return;
        };
        if top.rename_no_replace(ctx, temp.name(), BEGINS).is_ok() {
            temp.published();
            let _ = top.sync(ctx, Durability::Ordered);
        }
    }

    /// Publishes `bytes` as `name` in `folder` of history, or at its top,
    /// replacing what was there, ordered before what follows; false when
    /// it could not.
    pub(super) fn put(&self, ctx: &Ctx, folder: Option<&str>, name: &str, bytes: &[u8]) -> bool {
        if u64::try_from(bytes.len()).map_or(true, |n| n > MOMENT.value) {
            return false;
        }
        let dir = match folder {
            None => self.root.open_dir(ctx, &Rel::root()),
            Some(folder) => match self.folder(ctx, folder) {
                Err(FsError::NotFound) => self.root.open_dir(ctx, &Rel::root()).and_then(|top| {
                    match top.create_dir(ctx, folder) {
                        Ok(()) | Err(FsError::Exists) => self.folder(ctx, folder),
                        Err(error) => Err(error),
                    }
                }),
                other => other,
            },
        };
        let Ok(dir) = dir else {
            return false;
        };
        let Ok(temp) = Temp::write(ctx, &dir, bytes, FILE_MODE, Some(Durability::Ordered)) else {
            return false;
        };
        if dir.rename(ctx, temp.name(), name).is_err() {
            return false;
        }
        temp.published();
        dir.sync(ctx, Durability::Ordered).is_ok()
    }
}
