//! What a selection wrote (decision 49, `spec/refs-and-storage.md` §8): the
//! records of one run, or of one writer, or one app outside its folder,
//! over a span of time that name no run, file by file, for `history.plan`
//! and `history.undo` to judge and put back. It reads records and writes
//! nothing.

use super::{
    Act, Filter, History, NameKey, Record, may_name, named_run, parse_revision, random_u64,
    ref_mark, run_id,
};
use crate::ctx::Ctx;
use crate::fsroot::FsError;
use crate::refs::{Ref, SourceId};
use crate::store::Revision;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

/// What a plan or an undo takes back: the records that name `run`, or,
/// without one, the records whose writer declared `by`, or that the page
/// of `app` made outside that app's folder, from `since` to
/// `until` that name no run; of the Refs `refs` names alone, when given.
/// `by` is the key of the writer's name, made once (`NameKey`); the
/// moments are milliseconds since the epoch, both ends held.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Selection<'a> {
    pub(crate) run: Option<&'a str>,
    pub(crate) by: Option<&'a NameKey>,
    pub(crate) app: Option<&'a Ref>,
    pub(crate) since: Option<i64>,
    pub(crate) until: Option<i64>,
    pub(crate) refs: Option<&'a [Ref]>,
}

impl Selection<'_> {
    /// The records' names and moments it may hold, as `history.list`
    /// narrows them.
    fn filter(&self) -> Filter<'_> {
        Filter {
            target: None,
            run: self.run,
            by: self.by,
            app: self.app,
            since: self.since,
            until: self.until,
        }
    }

    /// Whether a record of this name may be one the selection holds, read
    /// from its name alone. A name whose marks this process cannot read
    /// may be any record.
    fn may_hold(&self, name: &str, refs: Option<&HashSet<String>>) -> bool {
        self.filter().may_hold(name)
            && refs.is_none_or(|marks| may_name(name, marks))
            && (self.run.is_some() || named_run(name).is_none())
    }

    /// Whether the selection holds `record`, read whole: a write, never a
    /// `seen`; of its run, or by its writer in its span and of no run; and
    /// of a Ref `refs` names, when given.
    fn holds(&self, record: &Record, target: &Ref) -> bool {
        record.op != Act::Seen
            && self.filter().holds(record)
            && (self.run.is_some() || record.run.as_deref().and_then(run_id).is_none())
            && self.refs.is_none_or(|refs| refs.contains(target))
    }
}

/// One file a selection wrote: what the first of its records on the file
/// replaced (`before`; none when it created the file), what the last left
/// (`after`; none when it deleted it), whether another writer's record
/// on the file lies between them, whether the selection also wrote the
/// file under another folder of its source, so that what its first
/// record here replaced may be what it left there, and the moment of its
/// last record on the file, in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Touched {
    pub(crate) target: Ref,
    pub(crate) before: Option<Revision>,
    pub(crate) after: Option<Revision>,
    pub(crate) mixed: bool,
    pub(crate) elsewhere: bool,
    pub(crate) last: u64,
}

/// A write on one file: the selection's, or another writer's.
#[derive(Debug, Clone)]
pub(super) struct Step {
    pub(super) name: String,
    pub(super) at: u64,
    pub(super) before: Option<Revision>,
    pub(super) after: Option<Revision>,
    pub(super) selected: bool,
}

/// The writes on one file, made under `root`, from the selection's first
/// to its last.
struct Steps {
    target: Ref,
    root: String,
    steps: Vec<Step>,
}

impl Steps {
    /// The span of the selection's writes, in milliseconds.
    fn span(&self) -> Option<(u64, u64)> {
        let mut selected = self.steps.iter().filter(|s| s.selected).map(|s| s.at);
        let first = selected.next()?;
        Some(selected.fold((first, first), |(a, b), at| (a.min(at), b.max(at))))
    }
}

/// A new id for the writes of one `history.undo`: `undo-` and 16
/// hexadecimal digits, so the undo is itself a run, and undone as one.
pub(crate) fn undo_run() -> String {
    format!("undo-{:016x}", random_u64())
}

impl History {
    /// Each file `selection` wrote under its source's folder, as `root_of`
    /// names it, in the order of the Refs' text. A record made under
    /// another folder, or of a source that is not mounted, is not
    /// selected: it is never restored (§8).
    pub(crate) fn selected(
        &self,
        ctx: &Ctx,
        selection: &Selection<'_>,
        root_of: &dyn Fn(&SourceId) -> Option<PathBuf>,
    ) -> Result<Vec<Touched>, FsError> {
        let marks: Option<HashSet<String>> = selection
            .refs
            .map(|refs| refs.iter().map(|r| ref_mark(&r.to_string())).collect());
        let read = |name: &str| selection.may_hold(name, marks.as_ref());
        let mut files: BTreeMap<String, Steps> = BTreeMap::new();
        let mut elsewhere: HashSet<String> = HashSet::new();
        for named in self.named_records(ctx, &read)? {
            let (name, record) = named?;
            let Ok(target) = Ref::parse(&record.target) else {
                continue;
            };
            if !selection.holds(&record, &target) {
                continue;
            }
            let Some(root) = root_of(target.source()) else {
                continue;
            };
            if root.to_string_lossy() != record.root {
                elsewhere.insert(record.target);
                continue;
            }
            let Some(step) = step(name, &record, true) else {
                continue;
            };
            files
                .entry(record.target)
                .or_insert_with(|| Steps {
                    target,
                    root: record.root,
                    steps: Vec::new(),
                })
                .steps
                .push(step);
        }
        self.others(ctx, &mut files)?;
        Ok(files
            .into_values()
            .filter_map(|mut file| {
                order(&mut file.steps);
                let first = file.steps.iter().position(|s| s.selected)?;
                let last = file.steps.iter().rposition(|s| s.selected)?;
                let span = &file.steps[first..=last];
                // Another writer's record between the selection's, or a
                // write no record names: each write replaced what the one
                // before it left, or something else wrote between them.
                let mixed = span.iter().any(|s| !s.selected)
                    || span.windows(2).any(|w| w[0].after != w[1].before);
                Some(Touched {
                    before: file.steps[first].before.clone(),
                    after: file.steps[last].after.clone(),
                    mixed,
                    elsewhere: elsewhere.contains(&file.target.to_string()),
                    last: file.steps[last].at,
                    target: file.target,
                })
            })
            .collect())
    }

    /// Of `touched`, the files on which a write the selection does not
    /// hold was recorded, under the folder its source is now as `root_of`
    /// names it, after the selection's last write on the file: what the
    /// file holds may be what that write made, though it holds the bytes
    /// the selection left. A `seen` is not a write. Within the millisecond
    /// of the selection's last write history keeps no order, so a write
    /// there counts only when it left what the selection left: one that
    /// left anything else cannot have left the file as it is, unless a
    /// later write, which counts, made it so again.
    pub(crate) fn written_since(
        &self,
        ctx: &Ctx,
        selection: &Selection<'_>,
        touched: &[Touched],
        root_of: &dyn Fn(&SourceId) -> Option<PathBuf>,
    ) -> Result<HashSet<String>, FsError> {
        let mut since = BTreeMap::new();
        for t in touched {
            since.insert(t.target.to_string(), (t.last, &t.after));
        }
        let Some(first) = since.values().map(|(last, _)| *last).min() else {
            return Ok(HashSet::new());
        };
        let window = Filter {
            since: Some(i64::try_from(first).unwrap_or(i64::MAX)),
            ..Filter::default()
        };
        let marks: HashSet<String> = since.keys().map(|t| ref_mark(t)).collect();
        let read = |name: &str| window.may_hold(name) && may_name(name, &marks);
        let mut found = HashSet::new();
        for named in self.named_records(ctx, &read)? {
            let (_, record) = named?;
            if record.op == Act::Seen || found.contains(&record.target) {
                continue;
            }
            let Some(&(last, left)) = since.get(&record.target) else {
                continue;
            };
            let Ok(target) = Ref::parse(&record.target) else {
                continue;
            };
            let here =
                root_of(target.source()).is_some_and(|root| root.to_string_lossy() == record.root);
            let later = record.at > last
                || (record.at == last
                    && parse_revision(record.after.as_deref()).is_none_or(|after| &after == left));
            if later && here && !selection.holds(&record, &target) {
                found.insert(record.target);
            }
        }
        Ok(found)
    }

    /// Adds to each file of `files` the other writers' writes on it made
    /// under the same root within the span of the selection's: a record
    /// the selection does not hold, and never a `seen`.
    fn others(&self, ctx: &Ctx, files: &mut BTreeMap<String, Steps>) -> Result<(), FsError> {
        let span = files
            .values()
            .filter_map(Steps::span)
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)));
        let Some((first, last)) = span else {
            return Ok(());
        };
        let window = Filter {
            since: Some(i64::try_from(first).unwrap_or(i64::MAX)),
            until: Some(i64::try_from(last).unwrap_or(i64::MAX)),
            ..Filter::default()
        };
        let marks: HashSet<String> = files.keys().map(|t| ref_mark(t)).collect();
        let selected: HashSet<String> = files
            .values()
            .flat_map(|f| f.steps.iter().map(|s| s.name.clone()))
            .collect();
        let read = |name: &str| {
            window.may_hold(name) && may_name(name, &marks) && !selected.contains(name)
        };
        for named in self.named_records(ctx, &read)? {
            let (name, record) = named?;
            if record.op == Act::Seen {
                continue;
            }
            let Some(file) = files.get_mut(&record.target) else {
                continue;
            };
            let within = file
                .span()
                .is_some_and(|(a, b)| (a..=b).contains(&record.at));
            if file.root != record.root || !within {
                continue;
            }
            if let Some(step) = step(name, &record, false) {
                file.steps.push(step);
            }
        }
        Ok(())
    }
}

/// `record` as a write on its file, when its revisions read.
fn step(name: String, record: &Record, selected: bool) -> Option<Step> {
    Some(Step {
        name,
        at: record.at,
        before: parse_revision(record.before.as_deref())?,
        after: parse_revision(record.after.as_deref())?,
        selected,
    })
}

/// `steps`, the writes on one file, in the order they were made: by time,
/// and among those made in the same millisecond, by the chain of what each
/// replaced and left — first the one that replaced what the last before
/// them left, else one that replaced what none of them left, else the
/// first by name — and each after the one whose result it replaced.
pub(super) fn order(steps: &mut Vec<Step>) {
    steps.sort_by(|a, b| (a.at, &a.name).cmp(&(b.at, &b.name)));
    let mut rest = std::mem::take(steps);
    let mut ordered: Vec<Step> = Vec::with_capacity(rest.len());
    while let Some(at) = rest.first().map(|s| s.at) {
        let size = rest.iter().take_while(|s| s.at == at).count();
        let mut group: Vec<Step> = rest.drain(..size).collect();
        while !group.is_empty() {
            let left = ordered.last().map(|s| &s.after);
            let linked = left.and_then(|left| group.iter().position(|s| &s.before == left));
            let head = || {
                (0..group.len()).find(|&k| {
                    !(0..group.len()).any(|m| m != k && group[m].after == group[k].before)
                })
            };
            let next = linked.or_else(head).unwrap_or(0);
            ordered.push(group.remove(next));
        }
    }
    *steps = ordered;
}
