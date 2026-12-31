//! `core/history`: machine-local undo (`spec/refs-and-storage.md` §6, §8,
//! decision 20).
//!
//! Layout, safe for several artidir processes at once:
//!
//! ```text
//! history/
//!   bytes/<sha256 hex>                 kept bytes, published with a no-replace
//!                                      rename; a digest already there is success
//!   activity/<ms>-<hex>-<marks>.json   one file per record; names sort by time
//!   seen/<sha256 hex>                  one marker per (root, Ref): the revision
//!                                      its last `seen` record saw
//!   held/<sha256 hex>                  one marker per (root, Ref): the revision
//!                                      an app's own file has now, kept with no
//!                                      record until it is replaced
//! ```
//!
//! A record's name begins with its time in milliseconds (16 digits) and a
//! random part, then marks its Ref, the bytes it kept, and the run it names
//! (`record_name`), so a look-up passes over other Refs' and other runs'
//! records unread. A name from before the marks is always read, and a name
//! without a run's mark names no run.
//!
//! Nothing here is flushed: history needs no flush of its own (§5.1), and
//! kept bytes are checked against their digest before a restore uses them.
//! Pruning holds the `flock` of `history/` without waiting and tolerates
//! files another process removed first. A write never fails because
//! history does.

use crate::clock::{Clock, from_unix_ms, unix_ms};
use crate::ctx::Ctx;
use crate::fsroot::{self, FsError, Listed, OpenDir, Root};
use crate::limits::as_usize;
use crate::limits::{
    HISTORY_MAX_AGE_DAYS, HISTORY_MAX_BYTES, HISTORY_MAX_RECORDS, HISTORY_MAX_VERSIONS, Limit,
};
use crate::policy::PrincipalKind;
use crate::refs::{OwnRoot, Ref, Rel, SourceId};
use crate::store::{
    self, Allow, Change, CheckBytes, Echo, Guards, Keeper, Op, Revision, StoreError, Temp, Written,
    random_u64, read_bounded,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// History's folder in machine state (`spec/refs-and-storage.md` §6).
pub(crate) const FOLDER: &str = "history";
const BYTES: &str = "bytes";
const ACTIVITY: &str = "activity";
const SEEN: &str = "seen";
const HELD: &str = "held";
/// How old what is held of a file that stays as it is may grow before it is
/// kept again, so that it never comes near `HistoryMaxAgeDays`.
pub(crate) const HOLD_AGAIN: Duration = Duration::from_secs(86_400);
/// The time of the last prune by any process, in milliseconds since the
/// epoch by the injected clock.
const PRUNED: &str = "pruned";
/// A durable write prunes at most this often, across every process.
const PRUNE_EVERY: Duration = Duration::from_secs(600);
/// The largest activity record read back (`spec/limits.md`).
const RECORD: Limit = crate::limits::HISTORY_RECORD;
/// The largest marker read back: a revision.
const MARKER: Limit = Limit::new("HistoryMarkerMaxBytes", 128);
/// History holds the user's content: their files alone.
const FILE_MODE: u32 = 0o600;
/// Random record names tried before giving up.
const ATTEMPTS: usize = 8;

/// What a record says happened (`history.list` `op`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Act {
    Create,
    Write,
    Delete,
    Restore,
    Seen,
}

/// Whether history kept the bytes a change removed (`history.list`
/// `history`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kept {
    Kept,
    Skipped,
}

/// The key of a writer's name a filter selects by (`name_key`), made once
/// for every record it is held against. A name with no key holds none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NameKey(Option<String>);

impl NameKey {
    /// The key of `name`, cleaned as history keeps a name (`declared`).
    pub(crate) fn of(name: &str) -> Self {
        Self(name_key(name))
    }

    /// Whether `name`, a record's writer, has this key.
    fn holds(&self, name: Option<&str>) -> bool {
        self.0.is_some() && name.and_then(name_key) == self.0
    }
}

/// What `history.list` narrows its entries to, each member when given
/// (`spec/refs-and-storage.md` §8).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Filter<'a> {
    /// The one Ref the records are of.
    pub(crate) target: Option<&'a Ref>,
    /// The run the records name: an id, as `run_id` keeps one.
    pub(crate) run: Option<&'a str>,
    /// The key of the name the records' writers declared, made once when
    /// the filter is: a record is held when its writer's name, or the
    /// proposing agent's, has it.
    pub(crate) by: Option<&'a NameKey>,
    /// The app whose page made the writes outside its own folder.
    pub(crate) app: Option<&'a Ref>,
    /// The first moment, in milliseconds since the epoch, inclusive.
    pub(crate) since: Option<i64>,
    /// The last moment, in milliseconds since the epoch, inclusive.
    pub(crate) until: Option<i64>,
}

impl Filter<'_> {
    /// Whether a record of this name may be one the filter holds, read from
    /// its name alone: its time, its Ref's mark, its run's mark. A name
    /// whose marks this process cannot read may be any record.
    fn may_hold(&self, name: &str) -> bool {
        let at = name
            .get(..16)
            .filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse::<u64>().ok());
        if let Some(at) = at
            && !self.spans(at)
        {
            return false;
        }
        let Some((mark, _)) = marks(name) else {
            return true;
        };
        self.target.is_none_or(|t| mark == ref_mark(&t.to_string()))
            && self
                .run
                .is_none_or(|run| named_run(name) == Some(run_mark(run).as_str()))
    }

    /// Whether the filter holds `record`, read whole. Its Ref is the
    /// caller's to match.
    fn holds(&self, record: &Record) -> bool {
        self.spans(record.at)
            && self
                .run
                .is_none_or(|run| record.run.as_deref().and_then(run_id).as_deref() == Some(run))
            && self.by.is_none_or(|by| {
                by.holds(record.by.as_deref()) || by.holds(proposed(record.proposed.as_deref()))
            })
            && self
                .app
                .is_none_or(|app| record.app.as_deref() == Some(app.to_string().as_str()))
    }

    /// Whether `at`, in milliseconds, lies within `since` and `until`.
    fn spans(&self, at: u64) -> bool {
        let at = i64::try_from(at).unwrap_or(i64::MAX);
        self.since.is_none_or(|since| at >= since) && self.until.is_none_or(|until| at <= until)
    }
}

/// One activity entry, as `history.list` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) at: SystemTime,
    pub(crate) target: Ref,
    pub(crate) act: Act,
    pub(crate) actor: PrincipalKind,
    pub(crate) before: Option<Revision>,
    pub(crate) after: Option<Revision>,
    /// Whether the bytes this entry recorded (`before`, or `after` for
    /// `seen`) are kept and were kept under the source's current root.
    pub(crate) available: bool,
    pub(crate) history: Option<Kept>,
    /// The name the writer declared, as declared: it grants nothing.
    pub(crate) by: Option<String>,
    /// The run the write belongs to, as declared: it grants nothing.
    pub(crate) run: Option<String>,
    /// For a write that accepted a proposal, the agent whose proposal it
    /// was (`spec/refs-and-storage.md` §10).
    pub(crate) proposed: Option<String>,
    /// For a write a page made outside its app's folder, that app.
    pub(crate) app: Option<Ref>,
}

/// An activity record as stored. `root` is the source root it was made
/// under: machine-local, never sent.
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: u32,
    at: u64,
    root: String,
    #[serde(rename = "ref")]
    target: String,
    op: Act,
    principal: PrincipalKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<Kept>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proposed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app: Option<String>,
}

/// Why a restore did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RestoreError {
    /// No record of this revision for this Ref under this source root.
    NotRecorded,
    /// The bytes were pruned, or no longer match their digest.
    Gone,
    Store(StoreError),
}

impl From<FsError> for RestoreError {
    fn from(error: FsError) -> RestoreError {
        RestoreError::Store(StoreError::Fs(error))
    }
}

/// What a prune did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pruned {
    /// Another holder of the store is pruning.
    Busy,
    Done {
        records: usize,
        bytes: usize,
    },
}

/// Records, by name, and kept bytes, by digest, beyond their Ref's newest
/// versions (`History::beyond_versions`).
#[derive(Default)]
struct Beyond {
    records: HashSet<String>,
    bytes: HashSet<String>,
    /// For each Ref under its root, the newest of its records beyond, and
    /// the runs they name.
    cuts: HashMap<(String, String), reach::Taken>,
}

/// The history store of this machine.
pub(crate) struct History {
    root: Root,
    clock: Arc<dyn Clock>,
    max_bytes: u64,
    max_age: Duration,
    /// Kept versions of one Ref (`HistoryMaxVersions`).
    max_versions: u64,
    /// Activity records kept (`HistoryMaxRecords`).
    max_records: u64,
    /// The last prune this process knows of, its own or another's.
    pruned_at: Mutex<Option<SystemTime>>,
    /// The prunes this process ran.
    prunes: AtomicU64,
    /// What this process's looks learned of each source under a folder,
    /// so a read of the past, which keeps nothing on disk, reads only the
    /// records made since (`reach::Looks`).
    looks: reach::Looks,
}

impl History {
    /// Opens the history folder at `dir`, creating it and its folders.
    pub(crate) fn open(ctx: &Ctx, dir: &Path, clock: Arc<dyn Clock>) -> Result<History, FsError> {
        fsroot::create_dir_all(ctx, dir)?;
        let root = Root::open(ctx, SourceId::own(OwnRoot::History), dir)?;
        let top = root.open_dir(ctx, &Rel::root())?;
        for folder in [BYTES, ACTIVITY, SEEN, HELD] {
            match top.create_dir(ctx, folder) {
                Ok(()) | Err(FsError::Exists) => {}
                Err(error) => return Err(error),
            }
        }
        let history = History {
            root,
            clock,
            max_bytes: HISTORY_MAX_BYTES,
            max_age: Duration::from_secs(HISTORY_MAX_AGE_DAYS.saturating_mul(86_400)),
            max_versions: HISTORY_MAX_VERSIONS,
            max_records: HISTORY_MAX_RECORDS,
            pruned_at: Mutex::new(None),
            prunes: AtomicU64::new(0),
            looks: reach::Looks::default(),
        };
        history.begin(ctx);
        Ok(history)
    }

    #[cfg(test)]
    pub(crate) fn with_limits(self, max_bytes: u64, max_age: Duration) -> History {
        History {
            max_bytes,
            max_age,
            ..self
        }
    }

    #[cfg(test)]
    pub(crate) fn with_counts(self, max_versions: u64, max_records: u64) -> History {
        History {
            max_versions,
            max_records,
            ..self
        }
    }

    /// How many prunes this process ran.
    #[cfg(test)]
    pub(crate) fn prunes(&self) -> u64 {
        self.prunes.load(Ordering::Relaxed)
    }

    /// The keeper for one write by `actor` in the source whose root is at
    /// `root`.
    pub(crate) fn recording<'h>(&'h self, actor: PrincipalKind, root: &'h Path) -> Recording<'h> {
        Recording {
            history: self,
            actor,
            root,
            act: None,
            by: None,
            run: None,
            proposed: None,
            app: None,
        }
    }

    /// Records an app's entry as `seen` unless the newest record of it
    /// under this root saw this revision (`guest.open`, `app.entry`): a
    /// page put back on disk to one seen before is seen again. Never fails.
    ///
    /// The seen marker of a (root, Ref) holds the revision its last `seen`
    /// saw. It is written before the record, and any other record of the
    /// Ref removes it (`append`), so while it is there no record of the Ref
    /// followed that `seen`.
    pub(crate) fn seen(
        &self,
        ctx: &Ctx,
        root: &Path,
        target: &Ref,
        bytes: &[u8],
        actor: PrincipalKind,
    ) {
        let revision = Revision::of(bytes);
        let at = unix_ms(self.clock.now());
        let held = self.turned(ctx, root, target, Some(&revision), at);
        let marker = marker_of(&root.to_string_lossy(), &target.to_string());
        if self
            .marked(ctx, SEEN, &marker)
            .is_some_and(|m| m.revision == revision)
        {
            return;
        }
        self.saw(ctx, root, target, bytes, at, actor);
        if held {
            self.mark(ctx, HELD, &marker, &revision);
        }
    }

    /// Keeps `bytes` and records that `actor` saw them at `target`, in the
    /// millisecond `at`.
    fn saw(
        &self,
        ctx: &Ctx,
        root: &Path,
        target: &Ref,
        bytes: &[u8],
        at: u64,
        actor: PrincipalKind,
    ) {
        let revision = &Revision::of(bytes);
        let marker = marker_of(&root.to_string_lossy(), &target.to_string());
        // A marker not written says nothing: one left from before would
        // say what this record no longer follows.
        let marked = self.mark(ctx, SEEN, &marker, revision);
        if !marked {
            self.unmark(ctx, SEEN, &marker);
        }
        let kept = self.keep(ctx, bytes, revision);
        let recording = Recording {
            history: self,
            actor,
            root,
            act: Some(Act::Seen),
            by: None,
            run: None,
            proposed: None,
            app: None,
        };
        // Its act names it: seeing changes nothing, and no op is read.
        let record = Record {
            at,
            ..recording.record_of(&Change {
                op: Op::Create,
                target,
                before: None,
                after: Some(revision),
                kept: Some(kept),
            })
        };
        if !self.append(ctx, &record) && marked {
            self.unmark(ctx, SEEN, &marker);
        }
    }

    /// Holds what `target`, an app's own file, has now: `bytes`, or none
    /// when it is gone (`spec/refs-and-storage.md` §8). What it had when it
    /// was last held is recorded when it is no longer there, and so is what
    /// replaced it, so that history says which it was from when. Bytes that
    /// stay are kept again after [`HOLD_AGAIN`], so they are there to
    /// record however long ago they were written. Never fails.
    pub(crate) fn hold(&self, ctx: &Ctx, root: &Path, target: &Ref, bytes: Option<&[u8]>) {
        let revision = bytes.map(Revision::of);
        let now = unix_ms(self.clock.now());
        let was_held = self.turned(ctx, root, target, revision.as_ref(), now);
        let (Some(bytes), Some(revision)) = (bytes, revision) else {
            return;
        };
        let marker = marker_of(&root.to_string_lossy(), &target.to_string());
        let held = self.marked(ctx, HELD, &marker);
        if was_held && held.is_none() {
            self.seen(ctx, root, target, bytes, PrincipalKind::Shell);
        }
        if held.is_none_or(|held| self.is_old(&held)) && self.keep(ctx, bytes, &revision) {
            self.mark(ctx, HELD, &marker, &revision);
        }
    }

    /// Lets go of what is held of `target`, whose file has `now`, or is
    /// gone, when that is another version: a program other than the core
    /// replaced it, so it is recorded, as seen just before `at`, the time
    /// of the record that may follow it. Whether anything was held.
    fn turned(
        &self,
        ctx: &Ctx,
        root: &Path,
        target: &Ref,
        now: Option<&Revision>,
        at: u64,
    ) -> bool {
        let marker = marker_of(&root.to_string_lossy(), &target.to_string());
        let Some(held) = self.marked(ctx, HELD, &marker) else {
            return false;
        };
        if now == Some(&held.revision) {
            return true;
        }
        // A record of the last day already names it: the page an app
        // showed while it was edited is not told twice.
        let told = self
            .marked(ctx, SEEN, &marker)
            .is_some_and(|seen| seen.revision == held.revision && !self.is_old(&seen));
        if !told && let Some(bytes) = self.kept_bytes(ctx, &held.revision) {
            // The host's own look, which names nobody.
            let actor = PrincipalKind::Shell;
            self.saw(ctx, root, target, &bytes, at.saturating_sub(1), actor);
        }
        self.unmark(ctx, HELD, &marker);
        true
    }

    /// Whether `marked` was left [`HOLD_AGAIN`] ago or more, or at a time
    /// that cannot be told.
    fn is_old(&self, marked: &Marked) -> bool {
        let now = self.clock.now();
        marked
            .at
            .is_none_or(|at| now.duration_since(at).is_ok_and(|age| age >= HOLD_AGAIN))
    }

    /// What the marker `marker` in `folder` holds, when it is there.
    fn marked(&self, ctx: &Ctx, folder: &str, marker: &str) -> Option<Marked> {
        let open = self.folder(ctx, folder).ok()?.open_file(ctx, marker).ok()?;
        let bytes = read_bounded(ctx, &open, MARKER).ok()?;
        Some(Marked {
            revision: Revision::parse(std::str::from_utf8(&bytes).ok()?)?,
            at: open.meta.modified,
        })
    }

    /// Leaves `revision` in the marker `marker` in `folder`; false when it
    /// could not.
    fn mark(&self, ctx: &Ctx, folder: &str, marker: &str, revision: &Revision) -> bool {
        self.put(ctx, Some(folder), marker, revision.as_str().as_bytes())
    }

    /// Removes the marker `marker` in `folder`: what it says no longer
    /// holds.
    fn unmark(&self, ctx: &Ctx, folder: &str, marker: &str) {
        if let Ok(dir) = self.folder(ctx, folder) {
            let _ = dir.remove_file(ctx, marker);
        }
    }

    /// Activity, newest first, that `filter` holds: for its Ref, or without
    /// one the most recent in every source `root_of` names a root for.
    pub(crate) fn list(
        &self,
        ctx: &Ctx,
        filter: &Filter<'_>,
        limit: usize,
        root_of: &dyn Fn(&SourceId) -> Option<PathBuf>,
        keep: &dyn Fn(&Ref, bool) -> bool,
    ) -> Result<Vec<Entry>, FsError> {
        let target = filter.target.map(Ref::to_string);
        let mut entries = Vec::new();
        for record in self.records(ctx, &|name| filter.may_hold(name))? {
            if entries.len() == limit {
                break;
            }
            let record = record?;
            if target.as_ref().is_some_and(|t| t != &record.target) || !filter.holds(&record) {
                continue;
            }
            let Ok(found) = Ref::parse(&record.target) else {
                continue;
            };
            let current = root_of(found.source());
            if target.is_none() && current.is_none() {
                continue;
            }
            let same_root = current.is_some_and(|root| root.to_string_lossy() == record.root);
            if !keep(&found, same_root) {
                continue;
            }
            let Some(entry) = self.entry(ctx, record, found, same_root) else {
                continue;
            };
            entries.push(entry);
        }
        Ok(entries)
    }

    /// The newest change recorded for each of `targets` under its source's
    /// current root — who made it and the revision it left — in one pass
    /// over the log, newest first, stopping once every target is found.
    /// Only the records whose names may be of a target are read. `seen`
    /// records no change, so it is passed over.
    pub(crate) fn latest_changes(
        &self,
        ctx: &Ctx,
        targets: &[Ref],
        root_of: &dyn Fn(&SourceId) -> Option<PathBuf>,
    ) -> Result<HashMap<Ref, (PrincipalKind, Option<Revision>)>, FsError> {
        let mut wanted: HashMap<String, &Ref> =
            targets.iter().map(|t| (t.to_string(), t)).collect();
        let marks: HashSet<String> = wanted.keys().map(|t| ref_mark(t)).collect();
        let mut found = HashMap::new();
        for record in self.records(ctx, &|name| may_name(name, &marks))? {
            if wanted.is_empty() {
                break;
            }
            let record = record?;
            if record.op == Act::Seen {
                continue;
            }
            let Some(target) = wanted.get(&record.target).copied() else {
                continue;
            };
            let same_root =
                root_of(target.source()).is_some_and(|root| root.to_string_lossy() == record.root);
            if !same_root {
                continue;
            }
            let Some(after) = parse_revision(record.after.as_deref()) else {
                continue;
            };
            found.insert(target.clone(), (record.principal, after));
            wanted.remove(&record.target);
        }
        Ok(found)
    }

    /// The newest creation recorded for each of `targets` under its
    /// source's current root — who made the file and the revision it left
    /// — in one pass over the log, newest first, stopping once every target
    /// is found. A replace, a delete, and a restore are passed over, so a
    /// file removed since is still known by who made it.
    pub(crate) fn creations(
        &self,
        ctx: &Ctx,
        targets: &[Ref],
        root_of: &dyn Fn(&SourceId) -> Option<PathBuf>,
    ) -> Result<HashMap<Ref, (PrincipalKind, Option<Revision>)>, FsError> {
        let mut wanted: HashMap<String, &Ref> =
            targets.iter().map(|t| (t.to_string(), t)).collect();
        let marks: HashSet<String> = wanted.keys().map(|t| ref_mark(t)).collect();
        let mut found = HashMap::new();
        for record in self.records(ctx, &|name| may_name(name, &marks))? {
            if wanted.is_empty() {
                break;
            }
            let record = record?;
            if record.op != Act::Create {
                continue;
            }
            let Some(target) = wanted.get(&record.target).copied() else {
                continue;
            };
            let same_root =
                root_of(target.source()).is_some_and(|root| root.to_string_lossy() == record.root);
            if !same_root {
                continue;
            }
            let Some(after) = parse_revision(record.after.as_deref()) else {
                continue;
            };
            found.insert(target.clone(), (record.principal, after));
            wanted.remove(&record.target);
        }
        Ok(found)
    }

    /// The bytes kept of `revision` of `target`, a Ref of the source whose
    /// root is at `root` (`history.read`, and what `history.restore`
    /// writes back): only a revision recorded for that Ref under that root,
    /// and only while its kept bytes match their digest. It records
    /// nothing.
    pub(crate) fn read(
        &self,
        ctx: &Ctx,
        root: &Path,
        target: &Ref,
        revision: &Revision,
    ) -> Result<Vec<u8>, RestoreError> {
        if !self.recorded(ctx, root, target, revision)? {
            return Err(RestoreError::NotRecorded);
        }
        self.kept_bytes(ctx, revision).ok_or(RestoreError::Gone)
    }

    /// Whether a record of `target` made under `root` names `revision`, as
    /// what it replaced or what it left.
    fn recorded(
        &self,
        ctx: &Ctx,
        root: &Path,
        target: &Ref,
        revision: &Revision,
    ) -> Result<bool, FsError> {
        let target = target.to_string();
        let root_text = root.to_string_lossy();
        let wanted = Some(revision.as_str());
        let marks: HashSet<String> = [ref_mark(&target)].into();
        for record in self.records(ctx, &|name| may_name(name, &marks))? {
            let record = record?;
            if record.target == target
                && record.root == root_text
                && (record.before.as_deref() == wanted || record.after.as_deref() == wanted)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Writes recorded bytes back to `rel` in `root`: a digest-guarded
    /// replace with `base`, or a no-clobber create without. Only a revision
    /// recorded for that Ref under the root the guards' keeper records in
    /// is restored, and the restore is itself recorded.
    pub(crate) fn restore(
        &self,
        ctx: &Ctx,
        root: &Root,
        rel: &Rel,
        revision: &Revision,
        base: Option<&Revision>,
        guards: RestoreGuards<'_>,
    ) -> Result<Written, RestoreError> {
        let RestoreGuards {
            allow,
            check,
            keeper,
            echo,
        } = guards;
        let target = Ref::new(root.source().clone(), rel.clone());
        let bytes = self.read(ctx, keeper.root, &target, revision)?;
        let check = |target: &Ref| check(target, &bytes);
        // Recorded as a restore, by whoever restores, under the name the
        // keeper holds: a device's, as its other writes are.
        let keeper = Recording {
            act: Some(Act::Restore),
            ..keeper
        };
        let guards = Guards {
            allow,
            check: &check,
            keeper: &keeper,
            echo,
        };
        match base {
            Some(base) => store::replace_checked(ctx, root, rel, &bytes, base, guards),
            None => store::create_checked(ctx, root, rel, &bytes, store::Folders::NONE, guards),
        }
        .map_err(RestoreError::Store)
    }

    /// Drops each Ref's records and kept bytes beyond its versions' cap,
    /// records older than the age cap, and the oldest records beyond the
    /// records' cap; then bytes older than the age cap, then the oldest
    /// bytes until the rest fit the size cap. Records outlive bytes that
    /// age or size took, and then list as unavailable. It leaves its time
    /// for every process (`maybe_prune`).
    pub(crate) fn prune(&self, ctx: &Ctx) -> Result<Pruned, FsError> {
        let top = self.root.open_dir(ctx, &Rel::root())?;
        if !top.try_lock(ctx)? {
            return Ok(Pruned::Busy);
        }
        let now = self.clock.now();
        let cutoff = now
            .checked_sub(self.max_age)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let old = |entry: &Listed| entry.modified.is_some_and(|m| m < cutoff);
        let (activity, mut listed, whole) = self.listing(ctx, ACTIVITY, false)?;
        let mut beyond = self.beyond_versions(ctx, &listed)?;
        // A Ref's moment is kept before its records go; when it cannot be,
        // they stay (`spec/refs-and-storage.md` §8).
        // What is kept of a run's lost records lasts while a record of it
        // is listed, one this prune takes too: a record it publishes as the
        // prune runs is listed by the next.
        let live = reach::Live::of(listed.iter().map(|entry| entry.name.as_str()), whole);
        if !self.keep_cuts(ctx, &beyond.cuts, &live) {
            beyond = Beyond::default();
        }
        let mut records = 0;
        // Oldest first, by the time each name begins with. Past the
        // listing's bound the oldest of what it listed go, and the next
        // prune sees the rest.
        listed.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let max_records = usize::try_from(self.max_records).unwrap_or(usize::MAX);
        let aged = |entry: &Listed| record_ms(&entry.name).is_some_and(|ms| ms < unix_ms(cutoff));
        let mut gone: Vec<bool> = listed
            .iter()
            .map(|entry| aged(entry) || beyond.records.contains(&entry.name))
            .collect();
        let mut left = gone.iter().filter(|g| !**g).count();
        for gone in gone.iter_mut().filter(|g| !**g) {
            if left <= max_records {
                break;
            }
            *gone = true;
            left -= 1;
        }
        // The moment for all is kept before the records age or the cap
        // takes go; when it cannot be, only the records a Ref's own moment
        // stands for go.
        let cut_alone = |entry: &Listed| beyond.records.contains(&entry.name) && !aged(entry);
        let newest = listed
            .iter()
            .zip(&gone)
            .filter(|(entry, gone)| **gone && !cut_alone(entry))
            .filter_map(|(entry, _)| record_ms(&entry.name))
            .max();
        // With it, the (run, Ref) pairs of the records age or the cap takes.
        let taken: BTreeSet<String> = listed
            .iter()
            .zip(&gone)
            .filter(|(entry, gone)| **gone && !cut_alone(entry))
            .filter_map(|(entry, _)| reach::Live::pair(&entry.name))
            .collect();
        let moment = self.keep_moment(ctx, newest, &taken, &live);
        if moment.is_none() {
            for (entry, gone) in listed.iter().zip(gone.iter_mut()) {
                *gone = *gone && cut_alone(entry);
            }
        }
        for (entry, _) in listed.iter().zip(&gone).filter(|(_, gone)| **gone) {
            if removed(activity.remove_file(ctx, &entry.name))? {
                records += 1;
            }
        }
        for folder in [SEEN, HELD] {
            let (markers, listed) = self.files(ctx, folder, true)?;
            for entry in listed.iter().filter(|e| old(e)) {
                removed(markers.remove_file(ctx, &entry.name))?;
            }
        }
        let (kept, mut listed) = self.files(ctx, BYTES, true)?;
        let mut bytes = 0;
        listed.retain(|entry| {
            if !beyond.bytes.contains(&entry.name) {
                return true;
            }
            if matches!(removed(kept.remove_file(ctx, &entry.name)), Ok(true)) {
                bytes += 1;
            }
            false
        });
        listed.sort_by(|a, b| (a.modified, &a.name).cmp(&(b.modified, &b.name)));
        let mut total = listed
            .iter()
            .fold(0u64, |sum, e| sum.saturating_add(e.size));
        for entry in &listed {
            if !old(entry) && total <= self.max_bytes {
                break;
            }
            if removed(kept.remove_file(ctx, &entry.name))? {
                bytes += 1;
            }
            total = total.saturating_sub(entry.size);
        }
        if let Some(moment) = moment {
            self.drop_passed_cuts(ctx, moment, &live);
        }
        self.mark_pruned(ctx, &top, now, moment.is_some());
        self.prunes.fetch_add(1, Ordering::Relaxed);
        Ok(Pruned::Done { records, bytes })
    }

    /// What each Ref did before its newest `max_versions` kept versions,
    /// over the records `listed` in the activity: those records, and the
    /// kept bytes only they name. It goes before another Ref's undo, so one
    /// Ref that changes often never takes another's. Bytes a newer version
    /// of any Ref names stay.
    ///
    /// Each Ref mark's kept versions are counted first, from the names and
    /// from the records named before the marks, which are read: a mark with
    /// no more than `max_versions` has no Ref beyond them, so its other
    /// records are not read, and the bytes their kept marks may name stay.
    fn beyond_versions(&self, ctx: &Ctx, listed: &[Listed]) -> Result<Beyond, FsError> {
        let max = usize::try_from(self.max_versions).unwrap_or(usize::MAX);
        let unmarked = listed
            .iter()
            .filter(|entry| marks(&entry.name).is_none())
            .map(|entry| entry.name.clone())
            .collect();
        let unmarked: Vec<(String, Record)> =
            read_records(ctx, self.folder(ctx, ACTIVITY)?, unmarked).collect::<Result<_, _>>()?;
        let mut versions: HashMap<String, usize> = HashMap::new();
        for entry in listed {
            if let Some((mark, Some(_))) = marks(&entry.name) {
                *versions.entry(mark.to_owned()).or_default() += 1;
            }
        }
        for (_, record) in &unmarked {
            if kept_hex(record).is_some() {
                *versions.entry(ref_mark(&record.target)).or_default() += 1;
            }
        }
        let crowded = |mark: &str| versions.get(mark).is_some_and(|n| *n > max);
        let mut unread_kept: HashSet<&str> = HashSet::new();
        let mut read = Vec::new();
        for entry in listed {
            match marks(&entry.name) {
                Some((mark, _)) if crowded(mark) => read.push(entry.name.clone()),
                Some((_, kept)) => unread_kept.extend(kept),
                None => {}
            }
        }
        let mut records: Vec<(String, Record)> =
            read_records(ctx, self.folder(ctx, ACTIVITY)?, read).collect::<Result<_, _>>()?;
        let mut within = HashSet::new();
        for (name, record) in unmarked {
            if crowded(&ref_mark(&record.target)) {
                records.push((name, record));
            } else {
                within.extend(kept_hex(&record));
            }
        }
        records.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let mut counted: HashMap<(String, String), usize> = HashMap::new();
        let mut beyond = Beyond::default();
        for (name, record) in records {
            let hex = kept_hex(&record);
            let file = (record.root, record.target);
            let count = counted.entry(file.clone()).or_insert(0);
            if *count >= max {
                beyond.records.insert(name);
                beyond.bytes.extend(hex);
                let taken = beyond.cuts.entry(file).or_default();
                taken.newest = taken.newest.max(record.at);
                if let Some(run) = record.run.as_deref().and_then(run_id) {
                    taken.runs.insert(run_mark(&run));
                }
            } else if let Some(hex) = hex {
                *count += 1;
                within.insert(hex);
            }
        }
        beyond
            .bytes
            .retain(|hex| !within.contains(hex) && !unread_kept.contains(&hex[..MARK]));
        Ok(beyond)
    }

    /// Leaves the time of a prune for every process, under the lock the
    /// prune holds; a time not left is only a prune run again.
    /// When it `kept` its moments, it leaves it first as the time of a
    /// prune that did, and only then as the last prune's; otherwise it
    /// leaves the last prune's alone, which reads as an older core's, so
    /// any run may have lost records until a prune keeps them
    /// (`spec/refs-and-storage.md` §8).
    fn mark_pruned(&self, ctx: &Ctx, top: &OpenDir, at: SystemTime, kept: bool) {
        let text = unix_ms(at).to_string();
        let names: &[&str] = if kept {
            &[reach::PRUNED_KEPT, PRUNED]
        } else {
            &[PRUNED]
        };
        for name in names {
            let Ok(temp) = Temp::write(ctx, top, text.as_bytes(), FILE_MODE, None) else {
                return;
            };
            if top.rename(ctx, temp.name(), name).is_err() {
                return;
            }
            temp.published();
        }
    }

    /// The time of the last prune by any process; none before the first.
    fn last_pruned(&self, ctx: &Ctx) -> Option<SystemTime> {
        let open = self.root.open_file(ctx, &Rel::parse(PRUNED).ok()?).ok()?;
        let bytes = read_bounded(ctx, &open, Limit::new("HistoryPrunedMaxBytes", 32)).ok()?;
        let ms: u64 = std::str::from_utf8(&bytes).ok()?.trim().parse().ok()?;
        Some(from_unix_ms(ms))
    }

    /// Keeps bytes under their digest; true when they are kept, now or
    /// before. Bytes kept before are dated now, so that their age, which a
    /// prune goes by, is that of the last time.
    fn keep(&self, ctx: &Ctx, bytes: &[u8], revision: &Revision) -> bool {
        match self.publish(ctx, BYTES, revision.hex(), bytes) {
            Ok(()) => true,
            Err(StoreError::Fs(FsError::Exists)) => {
                if let Ok(kept) = self
                    .folder(ctx, BYTES)
                    .and_then(|dir| dir.open_file(ctx, revision.hex()))
                {
                    let _ = kept.file.into_std().set_modified(self.clock.now());
                }
                true
            }
            Err(_) => false,
        }
    }

    /// Kept bytes that still match their digest.
    fn kept_bytes(&self, ctx: &Ctx, revision: &Revision) -> Option<Vec<u8>> {
        let open = self
            .folder(ctx, BYTES)
            .ok()?
            .open_file(ctx, revision.hex())
            .ok()?;
        let bytes = read_bounded(ctx, &open, crate::limits::READ).ok()?;
        (&Revision::of(&bytes) == revision).then_some(bytes)
    }

    /// Adds a record under a fresh name; false when it could not.
    fn append(&self, ctx: &Ctx, record: &Record) -> bool {
        let Ok(json) = serde_json::to_vec(record) else {
            return false;
        };
        // A change to a Ref is a record a `seen` of it no longer follows,
        // and it keeps what it replaced; a version held that is not that
        // one was replaced on disk before it.
        if record.op != Act::Seen {
            let marker = marker_of(&record.root, &record.target);
            if let Ok(target) = Ref::parse(&record.target) {
                let before = parse_revision(record.before.as_deref()).flatten();
                let root = Path::new(&record.root);
                self.turned(ctx, root, &target, before.as_ref(), record.at);
            }
            self.unmark(ctx, HELD, &marker);
            self.unmark(ctx, SEEN, &marker);
        }
        for _ in 0..ATTEMPTS {
            let name = record_name(record, random_u64());
            match self.publish(ctx, ACTIVITY, &name, &json) {
                Ok(()) => return true,
                Err(StoreError::Fs(FsError::Exists)) => continue,
                Err(_) => return false,
            }
        }
        false
    }

    /// Publishes a file under `name` in a history folder, never replacing.
    fn publish(
        &self,
        ctx: &Ctx,
        folder: &str,
        name: &str,
        content: &[u8],
    ) -> Result<(), StoreError> {
        let dir = self.folder(ctx, folder)?;
        let temp = Temp::write(ctx, &dir, content, FILE_MODE, None)?;
        dir.rename_no_replace(ctx, temp.name(), name)?;
        temp.published();
        Ok(())
    }

    fn has(&self, ctx: &Ctx, folder: &str, name: &str) -> bool {
        self.folder(ctx, folder)
            .and_then(|dir| dir.open_file(ctx, name))
            .is_ok()
    }

    fn folder(&self, ctx: &Ctx, name: &str) -> Result<OpenDir, FsError> {
        let rel = Rel::parse(name).map_err(|_| FsError::InvalidName)?;
        self.root.open_dir(ctx, &rel)
    }

    /// A history folder and the files in it, with their sizes and dates
    /// when `meta` asks for them. Only the core writes here, so each kind
    /// comes from the folder's own entries.
    fn files(&self, ctx: &Ctx, name: &str, meta: bool) -> Result<(OpenDir, Vec<Listed>), FsError> {
        let (dir, files, _) = self.listing(ctx, name, meta)?;
        Ok((dir, files))
    }

    /// [`History::files`], and whether the listing held every file.
    fn listing(
        &self,
        ctx: &Ctx,
        name: &str,
        meta: bool,
    ) -> Result<(OpenDir, Vec<Listed>, bool), FsError> {
        let dir = self.folder(ctx, name)?;
        let max = as_usize::SCAN_MAX_ENTRIES;
        let (files, truncated) = dir.files(ctx, max, meta)?;
        Ok((dir, files, !truncated))
    }

    /// The readable records whose names `read` takes, newest first.
    fn records(
        &self,
        ctx: &Ctx,
        read: &dyn Fn(&str) -> bool,
    ) -> Result<impl Iterator<Item = Result<Record, FsError>> + use<>, FsError> {
        Ok(self
            .named_records(ctx, read)?
            .map(|named| named.map(|(_, record)| record)))
    }

    /// [`History::records`], each with its name.
    fn named_records(
        &self,
        ctx: &Ctx,
        read: &dyn Fn(&str) -> bool,
    ) -> Result<impl Iterator<Item = Result<(String, Record), FsError>> + use<>, FsError> {
        let (dir, listed) = self.files(ctx, ACTIVITY, false)?;
        let names = listed
            .into_iter()
            .map(|entry| entry.name)
            .filter(|name| read(name))
            .collect();
        Ok(read_records(ctx, dir, names))
    }

    fn entry(&self, ctx: &Ctx, record: Record, target: Ref, same_root: bool) -> Option<Entry> {
        let before = parse_revision(record.before.as_deref())?;
        let after = parse_revision(record.after.as_deref())?;
        let shown = if record.op == Act::Seen {
            &after
        } else {
            &before
        };
        let available = same_root
            && shown
                .as_ref()
                .is_some_and(|r| self.has(ctx, BYTES, r.hex()));
        Some(Entry {
            at: from_unix_ms(record.at),
            target,
            act: record.op,
            actor: record.principal,
            before,
            after,
            available,
            history: record.history,
            by: record.by.as_deref().and_then(declared),
            run: record.run.as_deref().and_then(run_id),
            proposed: proposed(record.proposed.as_deref()).map(str::to_owned),
            app: record.app.as_deref().and_then(|text| Ref::parse(text).ok()),
        })
    }

    /// Prunes when the last prune — by this process or by another, which
    /// leaves its time in `history/` — is old enough.
    fn maybe_prune(&self) {
        let now = self.clock.now();
        let due =
            |at: SystemTime| now < at || now.duration_since(at).is_ok_and(|d| d >= PRUNE_EVERY);
        {
            let mut last = self
                .pruned_at
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if last.is_some_and(|at| !due(at)) {
                return;
            }
            if let Some(at) = self.last_pruned(&Ctx::background())
                && !due(at)
            {
                *last = Some(at);
                return;
            }
            *last = Some(now);
        }
        let _ = self.prune(&Ctx::background());
    }
}

/// A change the activity log holds, as a report of use counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) at: SystemTime,
    pub(crate) target: Ref,
    pub(crate) actor: PrincipalKind,
    /// The name the writer declared, cleaned as `history.list` cleans it.
    pub(crate) by: Option<String>,
}

/// Every change the activity log of `state`, machine state's folder, holds
/// under the current root of its source, as `root_of` names it: creates,
/// writes, deletes, and restores, newest first. `seen` records no change,
/// so it is passed over. It only reads: a history that is not there yet
/// holds no changes, and none is made.
pub(crate) fn changes(
    ctx: &Ctx,
    state: &Root,
    root_of: &dyn Fn(&SourceId) -> Option<PathBuf>,
) -> Result<Vec<Changed>, FsError> {
    let activity = Rel::parse(FOLDER)
        .and_then(|history| history.join(ACTIVITY))
        .map_err(|_| FsError::InvalidName)?;
    let folder = match state.open_dir(ctx, &activity) {
        Ok(folder) => folder,
        Err(FsError::NotFound) => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let max = as_usize::SCAN_MAX_ENTRIES;
    let (files, _) = folder.files(ctx, max, false)?;
    let names = files.into_iter().map(|entry| entry.name).collect();
    let mut changes = Vec::new();
    for named in read_records(ctx, folder, names) {
        let (_, record) = named?;
        if record.op == Act::Seen {
            continue;
        }
        let Ok(target) = Ref::parse(&record.target) else {
            continue;
        };
        let same_root =
            root_of(target.source()).is_some_and(|root| root.to_string_lossy() == record.root);
        if !same_root {
            continue;
        }
        changes.push(Changed {
            at: from_unix_ms(record.at),
            target,
            actor: record.principal,
            by: record.by.as_deref().and_then(declared),
        });
    }
    Ok(changes)
}

/// The keeper for one write: keeps the bytes it removes and records it.
/// What a restore is held to and recorded as: `allow` for each Ref it
/// opens, `check` for the bytes it would write, as a write's check is
/// given its content, `keeper`, the recording of whoever restores, in
/// the source under whose root the revision must have been recorded, and
/// `echo`, which learns of its change before it is made.
pub(crate) struct RestoreGuards<'a> {
    pub(crate) allow: Allow<'a>,
    pub(crate) check: CheckBytes<'a>,
    pub(crate) keeper: Recording<'a>,
    pub(crate) echo: &'a dyn Echo,
}

pub(crate) struct Recording<'h> {
    history: &'h History,
    actor: PrincipalKind,
    root: &'h Path,
    /// Recorded instead of the store's operation (a restore).
    act: Option<Act>,
    /// The name the writer declared, cleaned.
    by: Option<String>,
    /// The run the write belongs to, when it is a run's id.
    run: Option<String>,
    /// The agent whose proposal the write accepts, when it is one.
    proposed: Option<String>,
    /// The app whose page writes, when one does.
    app: Option<Ref>,
}

impl Recording<'_> {
    /// The record this recording keeps of `change`: its own act, or the
    /// change's, by its principal and under its root.
    fn record_of(&self, change: &Change<'_>) -> Record {
        let act = self.act.unwrap_or(match change.op {
            Op::Replace => Act::Write,
            Op::Create => Act::Create,
            Op::Delete => Act::Delete,
        });
        Record {
            version: 1,
            at: unix_ms(self.history.clock.now()),
            root: self.root.to_string_lossy().into_owned(),
            target: change.target.to_string(),
            op: act,
            principal: self.actor,
            before: change.before.map(|r| r.as_str().to_owned()),
            after: change.after.map(|r| r.as_str().to_owned()),
            history: change
                .kept
                .map(|k| if k { Kept::Kept } else { Kept::Skipped }),
            by: self.by.clone(),
            run: self.run.clone(),
            proposed: self.proposed.clone(),
            app: self
                .app
                .as_ref()
                .filter(|app| !crate::policy::folded_within(change.target, app))
                .map(Ref::to_string),
        }
    }

    /// Records the name the writer declared, cleaned (`declared`).
    pub(crate) fn by(self, name: Option<&str>) -> Self {
        Recording {
            by: name.and_then(declared),
            ..self
        }
    }

    /// Records the run the write belongs to, when `id` is a run's id
    /// (`run_id`); any other is dropped, and the write goes on.
    pub(crate) fn running(self, id: Option<&str>) -> Self {
        Recording {
            run: id.and_then(run_id),
            ..self
        }
    }

    /// Records the agent whose proposal the write accepts, when `name` is
    /// an agent's name; any other is dropped, and the write goes on.
    pub(crate) fn proposed(self, name: Option<&str>) -> Self {
        Recording {
            proposed: proposed(name).map(str::to_owned),
            ..self
        }
    }

    /// Records the app whose page writes, for a write outside its folder.
    pub(crate) fn for_page_of(self, app: Option<Ref>) -> Self {
        Recording { app, ..self }
    }
}

/// An agent's name as a record keeps it: one that is not an agent's name
/// is none.
fn proposed(name: Option<&str>) -> Option<&str> {
    name.filter(|name| crate::proposals::is_agent_name(name))
}

impl Keeper for Recording<'_> {
    fn keep(&self, ctx: &Ctx, bytes: &[u8], revision: &Revision) -> bool {
        self.history.keep(ctx, bytes, revision)
    }

    fn record(&self, _ctx: &Ctx, change: &Change<'_>) {
        // The write is durable: record it even if the request's context has
        // run out since.
        let ctx = Ctx::background();
        let record = self.record_of(change);
        self.history.append(&ctx, &record);
        self.history.maybe_prune();
    }
}

/// A writer's declared name as history keeps it (`spec/refs-and-storage.md`
/// §8): without the characters the rule that shows text writes out
/// (`report::judged`), so the joiners Persian and emoji need stay where
/// they mean something; trimmed; at most `WriterNameMaxBytes`, cut at a
/// character boundary and cleaned again, so a cut leaves no joiner
/// without what it joins. None when nothing is left.
pub(crate) fn declared(text: &str) -> Option<String> {
    let max = as_usize::WRITER_NAME_MAX_BYTES;
    let clean = crate::report::kept(text);
    let mut cut = String::new();
    for c in clean.trim().chars() {
        if cut.len() + c.len_utf8() > max {
            break;
        }
        cut.push(c);
    }
    let kept = crate::report::kept(&cut);
    let kept = kept.trim_end();
    (!kept.is_empty()).then(|| kept.to_owned())
}

/// The key a writer's name is matched by (`spec/refs-and-storage.md` §8):
/// its declared form (`declared`) without the characters the rule keeps
/// only where they stand or never (`artidir_base::text::key`), trimmed.
/// A record that keeps a name as a core whose rule kept fewer selectors
/// kept it is found by the name as it is kept now, and names that differ
/// only in a selector, a joiner, a non-joiner, or a flag's tags are one
/// name, even where a reader sees them differ. None when nothing is left.
pub(crate) fn name_key(text: &str) -> Option<String> {
    declared(text)
        .map(|name| artidir_base::text::key(&name).trim().to_owned())
        .filter(|key| !key.is_empty())
}

/// A run's id as history keeps it (`spec/refs-and-storage.md` §8): the
/// grammar of an outbox file's id, `^[a-z0-9][a-z0-9-]{0,63}$`. None for
/// any other text, which names no run.
pub(crate) fn run_id(text: &str) -> Option<String> {
    artidir_base::grammar::is_name(text).then(|| text.to_owned())
}

/// What a marker of a Ref under a root says, and when it was left.
struct Marked {
    revision: Revision,
    at: Option<SystemTime>,
}

/// The name of the markers of a Ref under a root.
fn marker_of(root: &str, target: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"seen\0");
    hasher.update(root.as_bytes());
    hasher.update([0]);
    hasher.update(target.as_bytes());
    Revision::from_digest(&hasher.finalize()).hex().to_owned()
}

/// An optional revision from a record; `None` for one that is malformed.
fn parse_revision(text: Option<&str>) -> Option<Option<Revision>> {
    match text {
        None => Some(None),
        Some(text) => Revision::parse(text).map(Some),
    }
}

/// The digest of the bytes a record kept — `before`, or `after` for `seen`
/// — when it kept them.
fn kept_hex(record: &Record) -> Option<String> {
    if record.history != Some(Kept::Kept) {
        return None;
    }
    let kept = if record.op == Act::Seen {
        &record.after
    } else {
        &record.before
    };
    parse_revision(kept.as_deref())
        .flatten()
        .map(|r| r.hex().to_owned())
}

/// Hex digits in each mark of a record's name.
const MARK: usize = 8;

/// A record's name: `<ms, 16 digits>-<random, 16 hex>-<Ref mark>`, then
/// `-<kept mark>` when it kept bytes, then `~<run mark>` when it names a
/// run, then `.json`. The Ref mark begins the SHA-256 of the record's Ref,
/// the kept mark the kept bytes' digest, and the run mark the SHA-256 of
/// the run's id. Two Refs, two digests, or two runs may share a mark: a
/// record read is checked whole, and bytes a mark may name stay. A process
/// from before the run mark reads a name that bears one as a name from
/// before the marks, which is always read.
fn record_name(record: &Record, random: u64) -> String {
    let mut name = format!(
        "{:016}-{random:016x}-{}",
        record.at,
        ref_mark(&record.target)
    );
    if let Some(hex) = kept_hex(record) {
        name.push('-');
        name.push_str(&hex[..MARK]);
    }
    if let Some(run) = &record.run {
        name.push('~');
        name.push_str(&run_mark(run));
    }
    name.push_str(".json");
    name
}

/// The mark of a Ref, given as its text, in a record's name.
fn ref_mark(target: &str) -> String {
    Revision::from_digest(&Sha256::digest(target.as_bytes())).hex()[..MARK].to_owned()
}

/// The mark of a run, given as its id, in a record's name.
fn run_mark(run: &str) -> String {
    ref_mark(run)
}

/// Whether `text` is a mark: `MARK` hex digits.
fn is_mark(text: &str) -> bool {
    text.len() == MARK && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The run mark in a record's name whose marks are read (`marks`): none
/// when it names no run.
fn named_run(name: &str) -> Option<&str> {
    marks(name)?;
    let (_, run) = name.strip_suffix(".json")?.split_once('~')?;
    is_mark(run).then_some(run)
}

/// The marks in a record's name: its Ref's, and its kept bytes' when it
/// kept some. None for a name from before the marks, or that this process
/// cannot read.
fn marks(name: &str) -> Option<(&str, Option<&str>)> {
    let stem = name.strip_suffix(".json")?;
    let stem = match stem.split_once('~') {
        Some((body, run)) if is_mark(run) => body,
        Some(_) => return None,
        None => stem,
    };
    let mut parts = stem.split('-').skip(2);
    let mark = parts.next().filter(|m| is_mark(m))?;
    let kept = match parts.next() {
        Some(kept) if is_mark(kept) => Some(kept),
        Some(_) => return None,
        None => None,
    };
    parts.next().is_none().then_some((mark, kept))
}

/// Whether the record named `name` may be of a Ref marked as in `wanted`:
/// a name without marks may be of any.
fn may_name(name: &str, wanted: &HashSet<String>) -> bool {
    marks(name).is_none_or(|(mark, _)| wanted.contains(mark))
}

/// The records named `names` in the activity folder `dir`, newest first,
/// each with its name. A record that cannot be read or parsed is skipped:
/// it may be one another process just pruned.
fn read_records(
    ctx: &Ctx,
    dir: OpenDir,
    mut names: Vec<String>,
) -> impl Iterator<Item = Result<(String, Record), FsError>> + use<> {
    names.sort_unstable_by(|a, b| b.cmp(a));
    let ctx = ctx.clone();
    names.into_iter().filter_map(move |name| {
        if let Err(stop) = ctx.check() {
            return Some(Err(stop.into()));
        }
        let record = read_record(&ctx, &dir, &name)?;
        Some(Ok((name, record)))
    })
}

/// The record named `name` in the activity folder `dir`: none when it
/// cannot be read or parsed, as one another process just pruned.
fn read_record(ctx: &Ctx, dir: &OpenDir, name: &str) -> Option<Record> {
    let open = dir.open_file(ctx, name).ok()?;
    let bytes = read_bounded(ctx, &open, RECORD).ok()?;
    serde_json::from_slice::<Record>(&bytes).ok()
}

/// What a read that guesses nothing found under a record's name: a record,
/// or a file that is not one, too large or not a record this core reads.
/// A record is published whole under its name, so a file that is not one
/// stays as it is until a prune takes it.
#[derive(Debug)]
enum Found {
    Record(Box<Record>),
    Malformed,
}

#[cfg(test)]
thread_local! {
    /// Whether the next record a read that guesses nothing reads fails as
    /// a disk may, though the record is there.
    pub(crate) static RECORD_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The record named `name` in `dir`, for a read that guesses nothing (a
/// read of the past, a look at a source's records): none when it is not
/// there, as a prune leaves it; `Malformed` when what is there is not a
/// record; an error when it could not be read, so that what it says is
/// never guessed.
fn read_found(ctx: &Ctx, dir: &OpenDir, name: &str) -> Result<Option<Found>, FsError> {
    #[cfg(test)]
    if RECORD_FAILS.take() {
        return Err(FsError::Io(std::io::ErrorKind::Other));
    }
    let open = match dir.open_file(ctx, name) {
        Ok(open) => open,
        Err(FsError::NotFound) => return Ok(None),
        // A folder, a link, or a device under a record's name: not one.
        Err(
            FsError::IsFolder | FsError::NotRegular | FsError::Forbidden | FsError::InvalidName,
        ) => {
            return Ok(Some(Found::Malformed));
        }
        Err(error) => return Err(error),
    };
    let bytes = match read_bounded(ctx, &open, RECORD) {
        Ok(bytes) => bytes,
        Err(StoreError::TooLarge { .. }) => return Ok(Some(Found::Malformed)),
        Err(StoreError::Fs(error)) => return Err(error),
        Err(_) => return Err(FsError::Io(std::io::ErrorKind::Other)),
    };
    Ok(Some(match serde_json::from_slice::<Record>(&bytes) {
        Ok(record) => Found::Record(Box::new(record)),
        Err(_) => Found::Malformed,
    }))
}

/// The files named `names` in the activity folder `dir` that are records'
/// names, newest first, each with what a read that guesses nothing found
/// (`read_found`); those no longer there are left out.
fn read_found_all(
    ctx: &Ctx,
    dir: OpenDir,
    mut names: Vec<String>,
) -> impl Iterator<Item = Result<(String, Found), FsError>> + use<> {
    names.retain(|name| is_record_name(name));
    names.sort_unstable_by(|a, b| b.cmp(a));
    let ctx = ctx.clone();
    names.into_iter().filter_map(move |name| {
        if let Err(stop) = ctx.check() {
            return Some(Err(stop.into()));
        }
        match read_found(&ctx, &dir, &name) {
            Ok(None) => None,
            Ok(Some(found)) => Some(Ok((name, found))),
            Err(error) => Some(Err(error)),
        }
    })
}

/// Whether `name` is a record's: its time, then the rest, as `.json`. A
/// file being published has another name until it is whole.
fn is_record_name(name: &str) -> bool {
    name.ends_with(".json") && record_ms(name).is_some()
}

/// The time in a record's name.
fn record_ms(name: &str) -> Option<u64> {
    name.split_once('-')?.0.parse().ok()
}

/// Whether a removal removed something; a file another process removed
/// first is not an error.
fn removed(result: Result<(), FsError>) -> Result<bool, FsError> {
    match result {
        Ok(()) => Ok(true),
        Err(FsError::NotFound) => Ok(false),
        Err(error) => Err(error),
    }
}

// What history keeps of the moment its records begin, which an undo and
// a guest of the past read (`spec/refs-and-storage.md` §8).
mod reach;
pub(crate) use reach::{Losses, Reach};
mod past;
pub(crate) use past::{At, KeptBytes, Since, Wanted, Was};
mod undo;
pub(crate) use undo::{Selection, Touched, undo_run};

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
