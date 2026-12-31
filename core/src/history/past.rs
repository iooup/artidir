//! A file as it was at a moment (decision 49, `spec/refs-and-storage.md`
//! §8): where no record follows the moment, the file as the disk holds
//! it; where records follow, what the last record at or before the moment
//! left or saw, and, with none, what the first after it replaced, or saw.
//! Where the two disagree, the file was changed past the core between
//! them, and what it was at the moment is unknown. The entry a page opens
//! with is the page artidir had by then: what the last record at or before
//! the moment left or saw, whether or not a record follows; with none,
//! what the first after it replaced or saw, or, with no record of it at
//! all, the page as the disk holds it. A past before its source's reach,
//! or its file's, is never guessed: what history no longer holds is
//! unknown. A call reads the activity once for every file it reads, then
//! the reach, and writes nothing.

use super::undo::{Step, order};
use super::{
    ACTIVITY, Act, BYTES, Found, History, Reach, is_record_name, marks, may_name, parse_revision,
    read_found, read_found_all, record_ms, ref_mark,
};
use crate::ctx::Ctx;
use crate::fsroot::FsError;
use crate::limits::Limit;
use crate::refs::{Ref, SourceId};
use crate::store::{Revision, read_bounded};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

/// A moment the past is read at, to the second: it holds every record made
/// in that second, so an entry's own `at`, as `history.list` gives it, is a
/// moment after that entry's write, and a reach given to the second is a
/// moment the past is held at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct At {
    /// The second's last millisecond since the epoch.
    end: u64,
}

impl At {
    /// The moment `secs` seconds after the epoch.
    pub(crate) fn second(secs: u64) -> At {
        At {
            end: secs.saturating_mul(1000).saturating_add(999),
        }
    }

    /// The second, as seconds since the epoch.
    pub(crate) fn seconds(self) -> u64 {
        self.end / 1000
    }

    /// The second's last millisecond since the epoch.
    pub(crate) fn end_ms(self) -> u64 {
        self.end
    }

    /// Whether a record made `ms` milliseconds after the epoch follows it.
    fn before(self, ms: u64) -> bool {
        ms > self.end
    }

    /// Whether history holds every write after it, by `reach`.
    pub(crate) fn held(self, reach: Reach) -> bool {
        reach.holds(self.end)
    }
}

/// What a file was at a moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Was {
    /// No record follows the moment, and for the entry a page opens with
    /// none at or before it either: the file is as the disk holds it.
    Now,
    /// It held the bytes of this revision.
    Held(Revision),
    /// It was not there.
    Absent,
    /// History no longer holds what it was: its records, or its source's,
    /// begin after the moment, or the activity cannot be listed whole.
    Unknown,
}

impl Was {
    /// The file as a record left it, or found it: there with `revision`,
    /// or not there.
    fn left(revision: Option<Revision>) -> Was {
        revision.map_or(Was::Absent, Was::Held)
    }
}

/// The files one call reads of the past.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Wanted<'a> {
    /// These files alone, as a read names them, each where it resolves.
    Files(&'a [Ref]),
    /// Every file below this folder: a listing, which holds what the disk
    /// holds there and the files a record after the moment names.
    Below(&'a Ref),
}

#[cfg(test)]
thread_local! {
    /// What a test runs once, after `since` lists the activity and before
    /// it reads the records: a prune that races a read.
    pub(crate) static LISTED: std::cell::Cell<Option<fn(&History)>> =
        const { std::cell::Cell::new(None) };
}

/// One record of a file: the step it made, and what it says happened.
type Made = (Step, Act);

/// What history says of the files one call reads of one source at a
/// moment, from one reading of the activity, after which the source's
/// reach was read.
#[derive(Debug)]
pub(crate) struct Since {
    at: At,
    /// For each file a record after the moment names, the first of them.
    first: HashMap<Ref, Made>,
    /// For each of those files, and for the entry, what the last record at
    /// or before the moment left, or saw, where one is held.
    last: HashMap<Ref, Option<Revision>>,
    /// The entry a page of the moment is opened with, where it is among
    /// the files asked for: judged as the page artidir had by then.
    entry: Option<Ref>,
    /// The source's reach, read after the records.
    reach: Reach,
    /// Whether the activity was listed whole, every record it may hold of
    /// the files asked for was read, and the source's reach holds the
    /// moment: when not, nothing of the source is known.
    held: bool,
    /// What is not known of single files: those whose records could not be
    /// read as records, by Ref and by the mark a record's name gives.
    unknown: Unknown,
}

/// The files whose past a reading cannot tell: a record of one of them was
/// there and was not a record, or its revisions did not read.
#[derive(Debug, Default)]
struct Unknown {
    refs: HashSet<Ref>,
    marks: HashSet<String>,
}

impl Unknown {
    fn holds(&self, target: &Ref) -> bool {
        self.refs.contains(target)
            || (!self.marks.is_empty() && self.marks.contains(&ref_mark(&target.to_string())))
    }
}

impl Since {
    /// Whether history holds the source at the moment, every record that
    /// may name the files asked for read: when not, every file is unknown,
    /// and a listing knows nothing.
    pub(crate) fn held(&self) -> bool {
        self.held
    }

    /// What `target`, a file of the source at `root`, was at the moment;
    /// the entry a page of the moment is opened with, as the page artidir
    /// had by then.
    pub(crate) fn was(&self, history: &History, ctx: &Ctx, root: &Path, target: &Ref) -> Was {
        let own = history.reach_within(ctx, self.reach, target, root);
        if !self.held || !self.at.held(own) || self.unknown.holds(target) {
            return Was::Unknown;
        }
        let entry = self.entry.as_ref() == Some(target);
        let Some((first, act)) = self.first.get(target) else {
            // No record follows the moment: the file as the disk holds it,
            // but the entry, which the last record at or before it left or
            // saw, wherever one is held, so a page changed past the core
            // since is never the page of now.
            return match self.last.get(target) {
                Some(last) if entry => Was::left(last.clone()),
                _ => Was::Now,
            };
        };
        // What the file was just before the first record after the moment:
        // what it replaced, or, a `seen`, which changes nothing, what it saw.
        let came = if *act == Act::Seen {
            &first.after
        } else {
            &first.before
        };
        match self.last.get(target) {
            Some(after) if entry || after == came => Was::left(after.clone()),
            // Changed past the core between the two: not known.
            Some(_) => Was::Unknown,
            None => Was::left(came.clone()),
        }
    }

    /// The files below `folder` that a record after the moment names, and
    /// the entry where a record at or before it names it: those a listing
    /// of the moment holds that the disk may not.
    pub(crate) fn below<'s>(&'s self, folder: &'s Ref) -> impl Iterator<Item = &'s Ref> + 's {
        let entry = self
            .entry
            .iter()
            .filter(|entry| !self.first.contains_key(*entry) && self.last.contains_key(*entry));
        self.first.keys().chain(entry).filter(move |file| {
            file.source() == folder.source()
                && file.rel() != folder.rel()
                && file.rel().is_within(folder.rel())
        })
    }
}

/// A record's step, when its revisions read.
fn step_of(name: String, record: &super::Record) -> Option<Step> {
    let before = parse_revision(record.before.as_deref())?;
    let after = parse_revision(record.after.as_deref())?;
    Some(Step {
        name,
        at: record.at,
        before,
        after,
        selected: false,
    })
}

/// `made`, the records of one file, in the order they were made, each
/// with what it says happened.
fn ordered(made: Vec<Made>) -> Vec<Made> {
    let mut acts: HashMap<String, Act> = HashMap::new();
    let mut steps = Vec::with_capacity(made.len());
    for (step, act) in made {
        acts.insert(step.name.clone(), act);
        steps.push(step);
    }
    order(&mut steps);
    steps
        .into_iter()
        .filter_map(|step| {
            let act = acts.get(&step.name).copied()?;
            Some((step, act))
        })
        .collect()
}

impl History {
    /// What history says, at `at`, of the files `wanted` names in `source`,
    /// whose folder is `root`: the records after `at` that name them, read
    /// once, and of each file those name, and of `entry`, the entry a page
    /// of `at` is opened with where `wanted` holds it, the last record at
    /// or before `at`; then the source's reach (`past_reach`), so a prune
    /// that took a record read meanwhile is seen, as it keeps its moment
    /// before it takes the records. Nothing is written.
    pub(crate) fn since(
        &self,
        ctx: &Ctx,
        source: &SourceId,
        root: &Path,
        at: At,
        wanted: Wanted<'_>,
        entry: Option<&Ref>,
    ) -> Result<Since, FsError> {
        let (dir, listed, whole) = self.listing(ctx, ACTIVITY, false)?;
        #[cfg(test)]
        if let Some(hook) = LISTED.with(std::cell::Cell::take) {
            hook(self);
        }
        let root_text = root.to_string_lossy();
        let named: HashSet<String> = match wanted {
            Wanted::Files(files) => files.iter().map(ToString::to_string).collect(),
            Wanted::Below(_) => HashSet::new(),
        };
        let named_marks: HashSet<String> = named.iter().map(|t| ref_mark(t)).collect();
        let (mut after_names, mut before_names) = (Vec::new(), Vec::new());
        for entry in listed.into_iter().filter(|e| is_record_name(&e.name)) {
            match record_ms(&entry.name) {
                Some(ms) if !at.before(ms) => before_names.push(entry.name),
                _ => after_names.push(entry.name),
            }
        }
        if matches!(wanted, Wanted::Files(_)) {
            after_names.retain(|name| may_name(name, &named_marks));
        }
        let mut after: HashMap<Ref, Vec<Made>> = HashMap::new();
        let mut unknown = Unknown::default();
        // Whether every record after the moment that may name a file asked
        // for was read as one.
        let mut whole_records = true;
        for read in read_found_all(ctx, self.folder(ctx, ACTIVITY)?, after_names) {
            let (name, found) = read?;
            let record = match found {
                Found::Record(record) => record,
                Found::Malformed => {
                    match (wanted, marks(&name)) {
                        (Wanted::Files(_), Some((mark, _))) => {
                            unknown.marks.insert(mark.to_owned());
                        }
                        _ => whole_records = false,
                    }
                    continue;
                }
            };
            if !at.before(record.at) || record.root != root_text {
                continue;
            }
            let Ok(found) = Ref::parse(&record.target) else {
                match (wanted, marks(&name)) {
                    (Wanted::Files(_), Some((mark, _))) => {
                        unknown.marks.insert(mark.to_owned());
                    }
                    _ => whole_records = false,
                }
                continue;
            };
            let asked = match wanted {
                Wanted::Files(_) => named.contains(&record.target),
                Wanted::Below(folder) => {
                    found.source() == folder.source()
                        && found.rel() != folder.rel()
                        && found.rel().is_within(folder.rel())
                }
            };
            if !asked || found.source() != source {
                continue;
            }
            match step_of(name, &record) {
                Some(step) => after.entry(found).or_default().push((step, record.op)),
                None => {
                    unknown.refs.insert(found);
                }
            }
        }
        let first: HashMap<Ref, Made> = after
            .into_iter()
            .filter_map(|(file, made)| Some((file, ordered(made).into_iter().next()?)))
            .collect();
        let entry = entry
            .filter(|entry| {
                entry.source() == source
                    && match wanted {
                        Wanted::Files(files) => files.contains(entry),
                        Wanted::Below(folder) => {
                            entry.rel() != folder.rel() && entry.rel().is_within(folder.rel())
                        }
                    }
            })
            .cloned();
        let last = self.last_before(
            ctx,
            &dir,
            before_names,
            &root_text,
            first
                .keys()
                .chain(entry.iter().filter(|entry| !first.contains_key(*entry))),
            &mut unknown,
        )?;
        let reach = self.past_reach(ctx, source, root, false)?;
        Ok(Since {
            at,
            first,
            last,
            entry,
            reach,
            held: whole && whole_records && at.held(reach),
            unknown,
        })
    }

    /// Of each of `files`, what the last record made under `root` among
    /// `names`, the records at or before a moment, left or saw. The names
    /// are read newest first, and a file's are read only until the one
    /// before its last is passed, so each costs a record or two. A file
    /// whose last record may be one that is not a record, or whose
    /// revisions do not read, is put in `unknown`; a record that cannot be
    /// read fails the reading.
    fn last_before<'f>(
        &self,
        ctx: &Ctx,
        dir: &crate::fsroot::OpenDir,
        mut names: Vec<String>,
        root: &str,
        files: impl Iterator<Item = &'f Ref>,
        unknown: &mut Unknown,
    ) -> Result<HashMap<Ref, Option<Revision>>, FsError> {
        let mut by_mark: HashMap<String, Vec<String>> = HashMap::new();
        for file in files {
            let text = file.to_string();
            by_mark.entry(ref_mark(&text)).or_default().push(text);
        }
        if by_mark.is_empty() {
            return Ok(HashMap::new());
        }
        let wanted: HashSet<String> = by_mark.keys().cloned().collect();
        names.retain(|name| may_name(name, &wanted));
        names.sort_unstable_by(|a, b| b.cmp(a));
        // For each file, the time of its newest record found, and the
        // records of that millisecond.
        let mut found: HashMap<String, (u64, Vec<Made>)> = HashMap::new();
        for name in names {
            ctx.check()?;
            let Some(ms) = record_ms(&name) else {
                continue;
            };
            let theirs: Vec<&String> = match marks(&name) {
                Some((mark, _)) => by_mark.get(mark).into_iter().flatten().collect(),
                None => by_mark.values().flatten().collect(),
            };
            let open = theirs
                .iter()
                .any(|file| found.get(*file).is_none_or(|(newest, _)| *newest == ms));
            if !open {
                continue;
            }
            let record = match read_found(ctx, dir, &name)? {
                None => continue,
                Some(Found::Record(record)) => record,
                Some(Found::Malformed) => {
                    // It may be the last record of any of them still open.
                    for file in theirs {
                        if found.get(file).is_none_or(|(newest, _)| *newest == ms) {
                            unknown.refs.extend(Ref::parse(file).ok());
                        }
                    }
                    continue;
                }
            };
            if record.root != root {
                continue;
            }
            let Some(file) = theirs.into_iter().find(|file| **file == record.target) else {
                continue;
            };
            let (newest, made) = found.entry(file.clone()).or_insert((record.at, Vec::new()));
            if record.at != *newest {
                continue;
            }
            match step_of(name, &record) {
                Some(step) => made.push((step, record.op)),
                None => {
                    unknown.refs.extend(Ref::parse(file).ok());
                }
            }
        }
        Ok(found
            .into_iter()
            .filter_map(|(text, (_, made))| {
                let (last, _) = ordered(made).pop()?;
                Some((Ref::parse(&text).ok()?, last.after))
            })
            .collect())
    }

    /// The bytes kept of `revision`, while they match their digest; none
    /// when they are not kept, or are larger than a read.
    #[cfg(test)]
    pub(crate) fn kept(&self, ctx: &Ctx, revision: &Revision) -> Option<Vec<u8>> {
        self.kept_bytes(ctx, revision)
    }

    /// What is kept of `revision`, read within `cap`: its bytes, at most
    /// `cap`; or, when they pass it, their size once their digest is the
    /// revision's, so bytes kept wrong are never too large but not kept.
    pub(crate) fn kept_within(&self, ctx: &Ctx, revision: &Revision, cap: Limit) -> KeptBytes {
        let Ok(open) = self
            .folder(ctx, BYTES)
            .and_then(|dir| dir.open_file(ctx, revision.hex()))
        else {
            return KeptBytes::Not;
        };
        if open.meta.size <= cap.value {
            return match read_bounded(ctx, &open, cap) {
                Ok(bytes) if &Revision::of(&bytes) == revision => KeptBytes::Bytes(bytes),
                _ => KeptBytes::Not,
            };
        }
        if ctx.check().is_err() {
            return KeptBytes::Not;
        }
        let mut digest = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        let mut size = 0u64;
        loop {
            match (&open.file).read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    digest.update(buffer.get(..n).unwrap_or_default());
                    size = size.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return KeptBytes::Not,
            }
        }
        if &Revision::from_digest(&digest.finalize()) == revision {
            KeptBytes::TooLarge(size)
        } else {
            KeptBytes::Not
        }
    }

    /// How many bytes are kept of `revision`, as a listing gives a size
    /// without reading them; none when none are.
    pub(crate) fn kept_size(&self, ctx: &Ctx, revision: &Revision) -> Option<u64> {
        let open = self
            .folder(ctx, BYTES)
            .ok()?
            .open_file(ctx, revision.hex())
            .ok()?;
        Some(open.meta.size)
    }
}

/// What history kept of a revision, read within a cap
/// (`History::kept_within`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum KeptBytes {
    /// Its bytes, at most the cap.
    Bytes(Vec<u8>),
    /// Its bytes, the revision's, pass the cap: how many there are.
    TooLarge(u64),
    /// None are kept, or what is kept is not the revision's bytes.
    Not,
}

#[cfg(test)]
mod tests;
