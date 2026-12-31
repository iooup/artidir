//! A guest of the past (decision 49, `spec/refs-and-storage.md` §8): what
//! it reads is the file as it was at its moment, a listing is the listing
//! of that moment, and what history no longer holds is never guessed.
//!
//! Each call takes the disk first, then waits for the writes in the
//! folders it read (`store::settle`), then asks history once for all it
//! read: a write records its change while it holds its folder's lock, so
//! a change the disk showed is in history by then, and is read as after
//! the moment.

use super::{Result, check, fs_error, store_error};
use crate::clock::{from_unix_ms, unix_ms};
use crate::fsroot::{Bounds, EntryKind, FsError, Listing, Root, Unlisted};
use crate::guest::{self, Stored, StoredFile};
use crate::history::{At, History, KeptBytes, Since, Wanted, Was};
use crate::limits::{Limit, as_usize};
use crate::manifest::DATA;
use crate::policy::Op;
use crate::refs::{Ref, Rel};
use crate::rpc::codec::rfc3339;
use crate::rpc::dispatch::Call;
use crate::rpc::error::RpcError;
use crate::store::{self, Revision, StoreError};
use artidir_base::time::parse_rfc3339;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::SystemTime;

/// The moment `text` names, to the second (`At`): an RFC 3339 time, not
/// before 1970, and a second that has ended.
pub(super) fn moment(call: &Call<'_>, text: &str) -> Result<At> {
    let seconds = parse_rfc3339(text)
        .ok_or_else(|| RpcError::invalid_params("/at", "not an RFC 3339 time"))?;
    let seconds = u64::try_from(seconds)
        .map_err(|_| RpcError::invalid_params("/at", "a moment before 1970"))?;
    let at = At::second(seconds);
    // A moment is a second already ended: one whose end is to come could
    // still take a write.
    if at.end_ms() >= unix_ms(call.dispatcher.now()) {
        return Err(RpcError::invalid_params("/at", "a moment to come"));
    }
    Ok(at)
}

/// A moment as the API gives it: RFC 3339, to the second.
pub(super) fn time(seconds: u64) -> String {
    rfc3339(from_unix_ms(seconds.saturating_mul(1000)))
}

/// History, which the past is read from: a core that keeps none reads no
/// past.
pub(super) fn history<'c>(call: &Call<'c>) -> Result<&'c History> {
    call.dispatcher
        .history
        .as_deref()
        .ok_or_else(|| RpcError::unsupported("this core keeps no history, so no past"))
}

/// An error of history's own, about the past of `target`: a stop says it
/// stopped, and anything else that history cannot be read, so that what
/// it would have said is never guessed.
fn unread(error: FsError, target: &Ref) -> RpcError {
    match error {
        FsError::Stopped(stop) => RpcError::stopped(stop),
        _ => RpcError::gone(target),
    }
}

/// What history says at `at` of the files below `top`, a folder of the
/// source whose folder is `path`, `entry` among them the entry a page of
/// `at` is opened with.
pub(super) fn since(
    call: &Call<'_>,
    path: &Path,
    top: &Ref,
    at: At,
    entry: Option<&Ref>,
) -> Result<Since> {
    history(call)?
        .since(call.ctx, top.source(), path, at, Wanted::Below(top), entry)
        .map_err(|e| unread(e, top))
}

/// What a call learned of the past of some files of one source: what
/// history says of them, and the folders whose writes could not be waited
/// for, where what a file was is not known.
pub(super) struct Known {
    since: Since,
    unsettled: BTreeSet<Rel>,
}

impl Known {
    /// What `target`, a file of the source at `root`, was at the moment.
    pub(super) fn was(&self, history: &History, call: &Call<'_>, root: &Path, target: &Ref) -> Was {
        if target
            .rel()
            .parent()
            .is_some_and(|folder| self.unsettled.contains(&folder))
        {
            return Was::Unknown;
        }
        self.since.was(history, call.ctx, root, target)
    }
}

/// What history says at `at` of `files`, of the source whose folder is
/// `path`, `entry` among them the entry a page of `at` is opened with,
/// once the writes in their folders were waited for: asked again after
/// the disk was read for them. None when there are none.
pub(super) fn files_since(
    call: &Call<'_>,
    root: &Root,
    path: &Path,
    files: &[Ref],
    at: At,
    entry: Option<&Ref>,
) -> Result<Option<Known>> {
    let Some(first) = files.first() else {
        return Ok(None);
    };
    let folders: BTreeSet<Rel> = files.iter().filter_map(|f| f.rel().parent()).collect();
    let mut unsettled = BTreeSet::new();
    for folder in folders {
        if !settle(call, root, &folder)? {
            unsettled.insert(folder);
        }
    }
    let since = history(call)?
        .since(
            call.ctx,
            first.source(),
            path,
            at,
            Wanted::Files(files),
            entry,
        )
        .map_err(|e| unread(e, first))?;
    Ok(Some(Known { since, unsettled }))
}

/// Waits for the writes the core is making in the folder of `rel`: false
/// when a write may still hold it (`store::settle`).
fn settle(call: &Call<'_>, root: &Root, rel: &Rel) -> Result<bool> {
    store::settle(call.ctx, root, rel).map_err(|e| match e {
        StoreError::Fs(FsError::Stopped(stop)) => RpcError::stopped(stop),
        _ => call.internal("a folder's writes could not be waited for"),
    })
}

/// Where `target` resolves now, after in-root symlinks: the file, or the
/// name in its folder when it is not there, or the Ref as named when its
/// folder is not there either.
fn resolve(call: &Call<'_>, root: &Root, target: &Ref) -> Result<Ref> {
    match root.stat(call.ctx, target.rel()) {
        Ok(meta) => Ok(meta.resolved),
        Err(FsError::NotFound | FsError::NotAFolder) => {
            let (Some(parent), Some(name)) = (target.rel().parent(), target.rel().name()) else {
                return Ok(target.clone());
            };
            match root.open_dir(call.ctx, &parent) {
                Ok(dir) => dir
                    .resolved()
                    .join(name)
                    .map_err(|_| RpcError::invalid_ref()),
                Err(FsError::Stopped(stop)) => Err(RpcError::stopped(stop)),
                Err(_) => Ok(target.clone()),
            }
        }
        Err(error) => Err(fs_error(call, error, Some(target), Op::Read)),
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread read kept bytes for a read of the past.
    pub(super) static KEPT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a call learned of kept bytes it could not return, by revision: too
/// large, with their size, or not kept. Many files of one call may stand
/// on the same bytes; each is judged once.
type Refused = HashMap<Revision, Option<u64>>;

/// The bytes of `revision` of `target`: the disk's when `disk` holds them,
/// else what history kept, at most `cap`; `gone` when history kept none.
#[allow(clippy::too_many_arguments)]
fn bytes_of(
    call: &Call<'_>,
    history: &History,
    target: &Ref,
    resolved: &Ref,
    revision: Revision,
    disk: Option<&store::Read>,
    cap: Limit,
    refused: &mut Refused,
) -> Result<store::Read> {
    if let Some(read) = disk.filter(|read| read.revision == revision) {
        return Ok(read.clone());
    }
    let kept = match refused.get(&revision) {
        Some(Some(size)) => KeptBytes::TooLarge(*size),
        Some(None) => KeptBytes::Not,
        None => {
            #[cfg(test)]
            KEPT_READS.set(KEPT_READS.get() + 1);
            history.kept_within(call.ctx, &revision, cap)
        }
    };
    let bytes = match kept {
        KeptBytes::Bytes(bytes) => bytes,
        KeptBytes::TooLarge(size) => {
            refused.insert(revision, Some(size));
            return Err(RpcError::too_large(cap, size));
        }
        KeptBytes::Not => {
            refused.insert(revision, None);
            return Err(RpcError::gone(target));
        }
    };
    Ok(store::Read {
        bytes,
        revision,
        resolved: resolved.clone(),
    })
}

/// A file a call of the past reads: where it resolves, and what the disk
/// held when the call read it.
struct Pending<'c> {
    root: &'c Root,
    path: &'c Path,
    resolved: Ref,
    disk: std::result::Result<store::Read, StoreError>,
}

/// What a guest of the past reads of each of `targets` at `at`, in order,
/// at most `cap` each, under the caller's grants: by the rule of
/// `history::Since`, the disk's bytes, or what history kept, `not_found`
/// for a file that was not there, and `not_found` with `detail: "gone"`
/// where history no longer holds what it was, or where its folder's writes
/// could not be waited for. The disk is read first for every file, then
/// the folders' writes are waited for, then history is read once for each
/// source. With `budget`, the disk is read until the bytes it gave pass
/// it, and then the answers until the bytes they return, from the disk or
/// from history, pass it: the answer holds one result for each file
/// answered, the first always, and a cursor takes the rest.
pub(super) fn reads(
    call: &Call<'_>,
    targets: &[Ref],
    cap: Limit,
    budget: Option<u64>,
    at: At,
) -> Result<Vec<Result<store::Read>>> {
    let entry = call.dispatcher.guest_entry(call.principal);
    read_all(call, targets, cap, budget, at, entry.as_ref())
}

/// `reads`, with `entry`, asked for or as a file resolves, judged as the
/// file a page of the past opened with: the page artidir had then, on
/// every road it is read by (`Since::was`).
fn read_all(
    call: &Call<'_>,
    targets: &[Ref],
    cap: Limit,
    budget: Option<u64>,
    at: At,
    entry: Option<&Ref>,
) -> Result<Vec<Result<store::Read>>> {
    let history = history(call)?;
    let may = |r: &Ref| crate::policy::check(call.capability, Op::Read, r).is_ok();
    let mut pending: Vec<Result<Pending<'_>>> = Vec::new();
    let mut used = 0u64;
    for target in targets {
        let item = (|| {
            let (root, path) = super::open_source(call, target)?;
            let resolved = resolve(call, root, target)?;
            check(call, Op::Read, &resolved)?;
            let disk = store::read(call.ctx, root, target.rel(), cap, &may);
            Ok(Pending {
                root: root.as_ref(),
                path,
                resolved,
                disk,
            })
        })();
        if let Err(error) = &item
            && let Some(stop) = stopped(error)
        {
            return Err(stop);
        }
        if let Ok(Pending { disk: Ok(read), .. }) = &item {
            used = used.saturating_add(u64::try_from(read.bytes.len()).unwrap_or(u64::MAX));
        }
        pending.push(item);
        if budget.is_some_and(|budget| used > budget) {
            break;
        }
    }
    // The entry as it resolves, where a file read is it.
    let entry: Option<Ref> = entry.and_then(|page| {
        pending.iter().zip(targets).find_map(|(item, target)| {
            let item = item.as_ref().ok()?;
            (page == target || page == &item.resolved).then(|| item.resolved.clone())
        })
    });
    let mut folders = BTreeSet::new();
    let mut unsettled = BTreeSet::new();
    let mut files: HashMap<crate::refs::SourceId, (&Path, Vec<Ref>)> = HashMap::new();
    for item in pending.iter().flatten() {
        if let Some(parent) = item.resolved.rel().parent() {
            let folder = Ref::new(item.resolved.source().clone(), parent.clone());
            if folders.insert(folder.clone()) && !settle(call, item.root, &parent)? {
                unsettled.insert(folder);
            }
        }
        files
            .entry(item.resolved.source().clone())
            .or_insert_with(|| (item.path, Vec::new()))
            .1
            .push(item.resolved.clone());
    }
    let mut known: HashMap<crate::refs::SourceId, Result<Since>> = HashMap::new();
    for (source, (path, refs)) in files {
        let since = history
            .since(
                call.ctx,
                &source,
                path,
                at,
                Wanted::Files(&refs),
                entry.as_ref(),
            )
            .map_err(|e| match refs.first() {
                Some(first) => unread(e, first),
                None => RpcError::bug("a source with no file"),
            });
        if let Err(error) = &since
            && let Some(stop) = stopped(error)
        {
            return Err(stop);
        }
        known.insert(source, since);
    }
    let mut refused = Refused::new();
    let mut returned = 0u64;
    let mut answers = Vec::with_capacity(pending.len());
    for (item, target) in pending.into_iter().zip(targets) {
        let answer = (|| {
            let item = item?;
            let folder = item.resolved.rel().parent();
            if folder
                .is_some_and(|f| unsettled.contains(&Ref::new(item.resolved.source().clone(), f)))
            {
                return Err(RpcError::gone(target));
            }
            let since = known
                .get(item.resolved.source())
                .ok_or_else(|| RpcError::bug("a file read with no history"))?
                .as_ref()
                .map_err(|_| RpcError::gone(target))?;
            match since.was(history, call.ctx, item.path, &item.resolved) {
                Was::Now => item
                    .disk
                    .map_err(|e| store_error(call, e, target, Op::Read, None)),
                Was::Held(revision) => bytes_of(
                    call,
                    history,
                    target,
                    &item.resolved,
                    revision,
                    item.disk.as_ref().ok(),
                    cap,
                    &mut refused,
                ),
                Was::Absent => Err(RpcError::not_found(target)),
                Was::Unknown => Err(RpcError::gone(target)),
            }
        })();
        if let Ok(read) = &answer {
            returned = returned.saturating_add(u64::try_from(read.bytes.len()).unwrap_or(u64::MAX));
        }
        answers.push(answer);
        if budget.is_some_and(|budget| returned > budget) {
            break;
        }
    }
    Ok(answers)
}

/// What a guest of the past reads of the one file `target` at `at`, at
/// most `cap` (`reads`).
pub(super) fn read(call: &Call<'_>, target: &Ref, cap: Limit, at: At) -> Result<store::Read> {
    reads(call, std::slice::from_ref(target), cap, None, at)?
        .pop()
        .unwrap_or_else(|| Err(RpcError::bug("a read of one file answered none")))
}

/// The entry `target` a page of `at` is opened with, at most `cap`: the
/// page artidir had by then, what the last record at or before `at` wrote
/// or saw, whether or not a record follows, as each later read of the
/// guest takes it.
pub(super) fn entry(call: &Call<'_>, target: &Ref, cap: Limit, at: At) -> Result<store::Read> {
    read_all(
        call,
        std::slice::from_ref(target),
        cap,
        None,
        at,
        Some(target),
    )?
    .pop()
    .unwrap_or_else(|| Err(RpcError::bug("a read of one file answered none")))
}

/// The error that stops a whole call, when `error` is one: a stop.
fn stopped(error: &RpcError) -> Option<RpcError> {
    (error.reason == crate::rpc::api::ErrorReason::Unavailable
        && error
            .detail()
            .is_some_and(|d| d == "deadline" || d == "cancelled"))
    .then(|| error.clone())
}

/// One entry of a listing of the past.
#[derive(Debug, Clone)]
pub(super) struct Entry {
    /// Its Ref, in the folder as the disk or history names it.
    pub(super) target: Ref,
    pub(super) kind: EntryKind,
    /// A file's size then, when it is known: the disk's for a file as it
    /// is, the kept bytes' for one history holds.
    pub(super) size: Option<u64>,
    /// When it was last changed, for a file as the disk holds it.
    pub(super) modified: Option<SystemTime>,
    /// What history says the file was, for a file.
    pub(super) was: Was,
}

/// What a folder a walk reached means for the walk it stands for: its
/// listing to read, none to pass it over, or the error the walk answers.
pub(super) type Listed<'a> =
    dyn Fn(&Rel, std::result::Result<Listing, Unlisted>) -> Result<Option<Listing>> + 'a;

/// What a walk of the disk found, before history is asked: the files and
/// folders under its top, each folder listed, and whether it stopped short.
pub(super) struct Walked {
    pub(super) top: Ref,
    pub(super) entries: Vec<Entry>,
    folders: Vec<Rel>,
    pub(super) truncated: bool,
}

/// Walks `top` on the disk within a walk's bounds, through what `may`
/// allows, never through a symlink, as a walk of now does; `listed` says
/// what a folder that was not listed means, as the walk of now that this
/// stands for says it.
pub(super) fn walk_disk(
    call: &Call<'_>,
    root: &Root,
    top: &Ref,
    may: &dyn Fn(&Ref) -> bool,
    listed: &Listed<'_>,
) -> Result<Walked> {
    let mut walk = root.walk(call.ctx, top.rel(), Bounds::scan(), may);
    let mut entries = Vec::new();
    let mut folders = Vec::new();
    while let Some(reached) = walk.next() {
        let Some(listing) = listed(&reached.rel, reached.listing)? else {
            continue;
        };
        folders.push(listing.resolved.rel().clone());
        for item in &listing.entries {
            let kind = match item.kind {
                EntryKind::File | EntryKind::Folder => item.kind,
                EntryKind::Other | EntryKind::Forbidden => continue,
            };
            let Ok(rel) = reached.rel.join(&item.name) else {
                continue;
            };
            let target = Ref::new(top.source().clone(), rel);
            if !may(&target) {
                continue;
            }
            entries.push(Entry {
                target,
                kind,
                size: (kind == EntryKind::File).then_some(item.size),
                modified: item.modified,
                was: Was::Now,
            });
        }
    }
    Ok(Walked {
        top: top.clone(),
        entries,
        folders,
        truncated: walk.truncated(),
    })
}

impl Walked {
    /// The walk as it stood at `at`: the files made since left out, those
    /// removed since put back with the folders that held them, each file
    /// with what history says it was, and a folder only where a file of
    /// the moment lies under it, so a folder made since, or one that holds
    /// only files made since, is not given; in breadth-first order, by name
    /// in each level. Only what `may` allows is given; `entry`, the entry a
    /// page of `at` is opened with, as the page artidir had then. `gone`
    /// when history does not hold the source at `at`, or a folder's writes
    /// could not be waited for: never the disk as it is now in the past's
    /// place.
    pub(super) fn at(
        mut self,
        call: &Call<'_>,
        root: &Root,
        path: &Path,
        at: At,
        may: &dyn Fn(&Ref) -> bool,
        entry: Option<&Ref>,
    ) -> Result<Walked> {
        for folder in &self.folders {
            if !settle(call, root, folder)? {
                return Err(RpcError::gone(&self.top));
            }
        }
        let history = history(call)?;
        let since = since(call, path, &self.top, at, entry)?;
        if !since.held() {
            return Err(RpcError::gone(&self.top));
        }
        let mut kept: BTreeMap<Rel, Entry> = BTreeMap::new();
        for mut entry in std::mem::take(&mut self.entries) {
            if entry.kind == EntryKind::File {
                entry.was = since.was(history, call.ctx, path, &entry.target);
                if !held(history, call, &mut entry) {
                    continue;
                }
            }
            kept.insert(entry.target.rel().clone(), entry);
        }
        if !self.truncated {
            for file in since.below(&self.top) {
                if kept.contains_key(file.rel()) || !may(file) {
                    continue;
                }
                let mut entry = Entry {
                    target: file.clone(),
                    kind: EntryKind::File,
                    size: None,
                    modified: None,
                    was: since.was(history, call.ctx, path, file),
                };
                if !matches!(entry.was, Was::Held(_)) || !held(history, call, &mut entry) {
                    continue;
                }
                let mut folder = file.rel().parent();
                while let Some(rel) = folder.filter(|rel| rel != self.top.rel()) {
                    folder = rel.parent();
                    let target = Ref::new(self.top.source().clone(), rel.clone());
                    if !may(&target) {
                        continue;
                    }
                    kept.entry(rel).or_insert(Entry {
                        target,
                        kind: EntryKind::Folder,
                        size: None,
                        modified: None,
                        was: Was::Now,
                    });
                }
                kept.insert(file.rel().clone(), entry);
            }
        }
        let mut holding: BTreeSet<Rel> = BTreeSet::new();
        for entry in kept.values().filter(|e| e.kind == EntryKind::File) {
            let mut folder = entry.target.rel().parent();
            // A folder already held has its own folders held too.
            while let Some(rel) = folder.filter(|rel| !holding.contains(rel)) {
                folder = rel.parent();
                holding.insert(rel);
            }
        }
        kept.retain(|rel, entry| entry.kind == EntryKind::File || holding.contains(rel));
        let mut entries: Vec<Entry> = kept.into_values().collect();
        entries.sort_by_key(|entry| (entry.target.rel().segments().count(), entry.target.clone()));
        self.entries = entries;
        Ok(self)
    }
}

/// Whether `entry`, a file, was there at the moment, its size set to what
/// it held then where history knows it.
fn held(history: &History, call: &Call<'_>, entry: &mut Entry) -> bool {
    match &entry.was {
        Was::Absent => false,
        Was::Now => true,
        Was::Held(revision) => {
            entry.size = history.kept_size(call.ctx, revision);
            entry.modified = None;
            true
        }
        Was::Unknown => {
            entry.size = None;
            entry.modified = None;
            true
        }
    }
}

/// One folder's entries as they were at `at`, of the folder `folder`
/// resolves to, where history names its files: the entries directly in it
/// of a walk of it as it stood then (`Walked::at`), so a folder is there
/// only where a file of the moment lies under it; by name. `not_found`
/// when no file of the moment lies under it, whatever the disk holds there
/// now, unless the walk stopped short of what it holds.
pub(super) fn folder(
    call: &Call<'_>,
    root: &Root,
    path: &Path,
    folder: &Ref,
    at: At,
    may: &dyn Fn(&Ref) -> bool,
) -> Result<(Vec<Entry>, bool)> {
    let resolved = match root.open_dir(call.ctx, folder.rel()) {
        Ok(dir) => dir.resolved().clone(),
        Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
        // Not there now: what history holds below it, as it is named.
        Err(FsError::NotFound | FsError::NotAFolder) => folder.clone(),
        Err(error) => return Err(fs_error(call, error, Some(folder), Op::List)),
    };
    check(call, Op::List, &resolved)?;
    let top = resolved.rel();
    let listed = |rel: &Rel, listing: std::result::Result<Listing, Unlisted>| match listing {
        Ok(listing) => Ok(Some(listing)),
        Err(Unlisted::Failed(FsError::Stopped(stop))) => Err(RpcError::stopped(stop)),
        Err(Unlisted::Refused) if rel == top => Err(call.refused(folder, Op::List)),
        Err(Unlisted::Failed(error))
            if rel == top && !matches!(error, FsError::NotFound | FsError::NotAFolder) =>
        {
            Err(fs_error(call, error, Some(folder), Op::List))
        }
        Err(_) => Ok(None),
    };
    let page = call.dispatcher.guest_entry(call.principal);
    let walked = walk_disk(call, root, &resolved, may, &listed)?.at(
        call,
        root,
        path,
        at,
        may,
        page.as_ref(),
    )?;
    let mut entries: Vec<Entry> = walked
        .entries
        .into_iter()
        .filter(|entry| entry.target.rel().parent().as_ref() == Some(top))
        .collect();
    // A walk cut short may not have reached the files under it.
    if entries.is_empty() && !walked.truncated {
        return Err(RpcError::not_found(folder));
    }
    entries.sort_by(|a, b| a.target.rel().name().cmp(&b.target.rel().name()));
    Ok((entries, walked.truncated))
}

/// The moment from which history holds the past of `target`'s source
/// (`History::past_reach`), as milliseconds since the epoch; `gone` when
/// `at` is before it. The opener's look keeps what it learned, so the
/// guest's reads after it read little and write nothing.
pub(super) fn reach(call: &Call<'_>, path: &Path, target: &Ref, at: At) -> Result<u64> {
    let reach = history(call)?
        .past_reach(call.ctx, target.source(), path, true)
        .map_err(|e| unread(e, target))?;
    match reach.moment() {
        Some(moment) if at.held(reach) => Ok(moment),
        _ => Err(RpcError::gone(target)),
    }
}

/// The store a page of the past is composed with (decision 55,
/// `spec/refs-and-storage.md` §8): the key files of the app at `app` as they were at `at`, each
/// read as `may_read` allows, within `max_bytes` and `StorageMaxKeys`. A
/// key file whose value history no longer holds is left out, and the store
/// says it is not whole, as a store past its bound says. Nothing of it is
/// saved: the guest's state is never writable.
pub(super) fn stored(
    call: &Call<'_>,
    root: &Root,
    path: &Path,
    app: &Ref,
    may_read: &dyn Fn(&Ref) -> bool,
    max_bytes: u64,
    at: At,
) -> Result<Stored> {
    let now = guest::stored(call.ctx, root, app, may_read, max_bytes)
        .map_err(|e| fs_error(call, e, Some(app), Op::Read))?;
    if !now.read {
        return Ok(now);
    }
    let Ok(dir) = app
        .rel()
        .join(DATA)
        .and_then(|data| data.join(guest::STORAGE))
    else {
        return Ok(now);
    };
    let folder = Ref::new(app.source().clone(), dir);
    // A write may be making a key file: none of them is known.
    if !settle(call, root, folder.rel())? {
        return Ok(Stored {
            files: Vec::new(),
            read: true,
            page: false,
            truncated: true,
        });
    }
    let history = history(call)?;
    let since = since(call, path, app, at, None)?;
    let mut truncated = now.truncated;
    let mut files: BTreeMap<String, StoredFile> = BTreeMap::new();
    for file in now.files {
        let Ok(rel) = Rel::parse(&file.file).and_then(|below| app.rel().join_rel(&below)) else {
            continue;
        };
        let target = Ref::new(app.source().clone(), rel);
        match since.was(history, call.ctx, path, &target) {
            Was::Now => {
                files.insert(file.file.clone(), file);
            }
            Was::Absent => {}
            Was::Held(revision) => match kept_text(history, call, &revision, max_bytes) {
                Some(text) => {
                    files.insert(
                        file.file.clone(),
                        StoredFile {
                            text,
                            revision: revision.to_string(),
                            modified: 0,
                            ..file
                        },
                    );
                }
                None => truncated = true,
            },
            Was::Unknown => truncated = true,
        }
    }
    for target in since.below(&folder) {
        let (Some(name), Some(parent)) = (target.rel().name(), target.rel().parent()) else {
            continue;
        };
        if &parent != folder.rel()
            || !(name.ends_with(".json") || name.ends_with(".txt"))
            || !may_read(target)
        {
            continue;
        }
        let Some(file) = target.rel().below(app.rel()).map(|rel| rel.to_string()) else {
            continue;
        };
        if files.contains_key(&file) {
            continue;
        }
        match since.was(history, call.ctx, path, target) {
            Was::Held(revision) => match kept_text(history, call, &revision, max_bytes) {
                Some(text) => {
                    files.insert(
                        file.clone(),
                        StoredFile {
                            file,
                            text,
                            revision: revision.to_string(),
                            modified: 0,
                        },
                    );
                }
                None => truncated = true,
            },
            Was::Unknown => truncated = true,
            Was::Now | Was::Absent => {}
        }
    }
    let mut kept = Vec::new();
    let mut total = 0u64;
    for file in files.into_values() {
        let name = file.file.rsplit('/').next().unwrap_or_default();
        let size = u64::try_from(name.len().saturating_add(file.text.len())).unwrap_or(u64::MAX);
        if kept.len() >= as_usize::STORAGE_MAX_KEYS || total.saturating_add(size) > max_bytes {
            truncated = true;
            break;
        }
        total = total.saturating_add(size);
        kept.push(file);
    }
    Ok(Stored {
        files: kept,
        read: true,
        page: false,
        truncated,
    })
}

/// The text of the bytes history kept of `revision`, when it kept them,
/// they fit the store's `max_bytes`, and they are UTF-8.
fn kept_text(
    history: &History,
    call: &Call<'_>,
    revision: &Revision,
    max_bytes: u64,
) -> Option<String> {
    let cap = Limit::new("StorageMaxBytes", max_bytes);
    match history.kept_within(call.ctx, revision, cap) {
        KeptBytes::Bytes(bytes) => String::from_utf8(bytes).ok(),
        KeptBytes::TooLarge(_) | KeptBytes::Not => None,
    }
}
