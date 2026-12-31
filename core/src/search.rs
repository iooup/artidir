//! `core/search`: `catalog.search` (`spec/api.md` §3) — names,
//! manifest text, and tags from an in-memory index, and on request a
//! bounded scan of Markdown, text, and JSON contents.
//!
//! Query and text compare **folded**: Unicode case folding and canonical
//! decomposition, combining marks and tatweel removed, then ة→ه, ى→ي, ی→ي,
//! ٱ→ا — so `احمد` finds `أحمد` and `cafe` finds `café`.
//!
//! The index is a disposable projection of the disk (invariant I1): one
//! snapshot per source, rebuilt by a bounded scan when it is missing, when
//! the index is told that anything in the source may have changed, or when
//! it is older than `SearchSnapshotMaxAgeSecs`. Told which paths changed,
//! it scans their folders alone again. Either waits for the next request:
//! what tells of a change waits for no scan. A snapshot whose scan a change
//! crossed answers the request that built it; it is not kept, or the folder
//! that changed is scanned again. Nothing is persisted.

use crate::catalog::{self, ArtifactKind, Item};
use crate::ctx::Ctx;
use crate::fsroot::{Bounds, FsError, Kind, Root};
use crate::limits::as_usize;
use crate::limits::{CONTENT_SEARCH_MAX_FILE_BYTES, SEARCH_SNAPSHOT_MAX_AGE_SECS};
use crate::refs::{Ref, Rel, SourceId};
use crate::store;
use caseless::Caseless;
use std::collections::{BTreeSet, HashMap};
use std::panic::resume_unwind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// How many threads read the files of a content search, the request's own
/// among them.
const READERS: usize = 4;
/// How many folders the index scans again for the changes in them: past
/// it, scanning the source again costs less.
const STALE_MAX: usize = 64;
/// The longest snippet, in bytes.
const SNIPPET_MAX_BYTES: usize = 160;
const TATWEEL: char = '\u{0640}';

/// Folds text for search: NFD, case folding, NFD, combining marks and
/// tatweel removed, then the Arabic letter forms that readers treat as one.
pub(crate) fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    fold_onto(&mut folded, text);
    folded
}

/// Adds `text` to `folded` as [`fold`] folds it.
fn fold_onto(folded: &mut String, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        // ASCII has no marks or decompositions, and folds to lowercase:
        // only what lies between it goes by the tables.
        let end = rest.bytes().position(|b| !b.is_ascii());
        let (ascii, after) = rest.split_at(end.unwrap_or(rest.len()));
        let start = folded.len();
        folded.push_str(ascii);
        folded[start..].make_ascii_lowercase();
        let end = after.bytes().position(|b| b.is_ascii());
        let (other, after) = after.split_at(end.unwrap_or(after.len()));
        folded.extend(
            other
                .chars()
                .nfd()
                .default_case_fold()
                .nfd()
                .filter(|&c| !is_combining_mark(c) && c != TATWEEL)
                .map(|c| match c {
                    '\u{0629}' => '\u{0647}',              // ة → ه
                    '\u{0649}' | '\u{06CC}' => '\u{064A}', // ى, ی → ي
                    '\u{0671}' => '\u{0627}',              // ٱ → ا
                    c => c,
                }),
        );
        rest = after;
    }
}

/// What matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Match {
    Name,
    Content,
}

/// One result.
#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub(crate) item: Item,
    pub(crate) score: f64,
    pub(crate) matched: Match,
    /// For a content match: the matching line (untrusted, at most 160
    /// bytes) and its 1-based number.
    pub(crate) snippet: Option<String>,
    pub(crate) line: Option<u64>,
}

/// An indexed artifact with its folded text.
#[derive(Debug)]
struct Indexed {
    item: Item,
    name: String,
    text: Vec<String>,
}

/// One source's index.
#[derive(Debug)]
struct Snapshot {
    /// The folder it was found in ([`Root::identity`]): a source moved to
    /// another keeps its id, and a request that began before may end after.
    folder: (u64, u64),
    /// When the scan of the whole source ended.
    built: Instant,
    items: Vec<Arc<Indexed>>,
    truncated: bool,
    /// Whether an item may say what lies in another folder than its own
    /// ([`catalog::Scan`]).
    links: bool,
}

/// `item` with what a search compares.
fn indexed(item: Item) -> Arc<Indexed> {
    Arc::new(Indexed {
        name: fold(&item.name),
        text: item
            .manifest
            .iter()
            .flat_map(|m| m.text.iter().map(|t| fold(t)))
            .collect(),
        item,
    })
}

impl Snapshot {
    /// The source at `root` as it is now.
    fn of(ctx: &Ctx, root: &Root) -> Result<Snapshot, FsError> {
        let scan = catalog::scan(ctx, root, Bounds::scan())?;
        Ok(Snapshot {
            folder: root.identity(),
            built: Instant::now(),
            items: scan.items.into_iter().map(indexed).collect(),
            truncated: scan.truncated,
            links: scan.links,
        })
    }

    /// This snapshot with what lies in the folders `stale` as it is now,
    /// and each folder above them, which a file in it may make an app or
    /// name. None where only a scan of the whole source tells: one of them
    /// is the source's top, a link may show what changed elsewhere, or a
    /// bound was met.
    fn updated(
        &self,
        ctx: &Ctx,
        root: &Root,
        stale: &BTreeSet<Rel>,
    ) -> Result<Option<Snapshot>, FsError> {
        if self.truncated || self.links {
            return Ok(None);
        }
        let mut below = BTreeSet::new();
        for folder in stale {
            // Where it is gone, the nearest folder above it that is there,
            // and either in the name the system keeps for it.
            let mut folder = folder.clone();
            loop {
                ctx.check()?;
                if folder.is_root() {
                    return Ok(None);
                }
                match root.stat(ctx, &folder) {
                    Ok(meta) if meta.kind == Kind::Folder => {
                        below.insert(meta.resolved.rel().clone());
                        break;
                    }
                    _ => folder = folder.parent().unwrap_or_else(Rel::root),
                }
            }
        }
        // One inside another is scanned with it.
        let below: BTreeSet<Rel> = below
            .iter()
            .filter(|folder| {
                !folder
                    .parent()
                    .is_some_and(|parent| below.iter().any(|other| parent.is_within(other)))
            })
            .cloned()
            .collect();
        let mut above = BTreeSet::new();
        for folder in &below {
            let mut at = Some(folder.clone());
            while let Some(folder) = at.filter(|f| !f.is_root()) {
                at = folder.parent();
                above.insert(folder);
            }
        }
        let mut items: Vec<Arc<Indexed>> = self
            .items
            .iter()
            .filter(|kept| {
                let rel = kept.item.target.rel();
                !above.contains(rel) && !below.iter().any(|folder| rel.is_within(folder))
            })
            .cloned()
            .collect();
        for folder in &above {
            items.extend(catalog::describe_folder(ctx, root, folder)?.map(indexed));
        }
        let bounds = Bounds::scan();
        for folder in &below {
            let depth = bounds.depth.saturating_sub(folder.segments().count());
            let scan = catalog::scan_below(ctx, root, folder, Bounds { depth, ..bounds })?;
            if scan.truncated || scan.links {
                return Ok(None);
            }
            items.extend(scan.items.into_iter().map(indexed));
        }
        Ok((items.len() <= bounds.entries).then_some(Snapshot {
            items,
            truncated: false,
            links: false,
            ..*self
        }))
    }
}

/// The in-memory index of every source.
#[derive(Debug)]
pub(crate) struct Index {
    slots: Mutex<HashMap<SourceId, Slot>>,
    /// Held while a snapshot is built, so that requests which need the same
    /// one do not each build it. [`Index::invalidate`] never takes it: a
    /// write and the watch wait for no scan.
    building: Mutex<()>,
    max_age: Duration,
}

/// One source's place in the index.
#[derive(Debug, Default)]
struct Slot {
    /// How many times the source was invalidated: a snapshot whose scan
    /// began before the last of them is not kept.
    dropped: u64,
    snapshot: Option<Arc<Snapshot>>,
    /// The folders something changed in since the scan of `snapshot`, or of
    /// the one being built, began.
    stale: BTreeSet<Rel>,
}

impl Slot {
    fn invalidate(&mut self) {
        self.dropped += 1;
        self.snapshot = None;
        self.stale.clear();
    }
}

impl Default for Index {
    fn default() -> Index {
        Index {
            slots: Mutex::new(HashMap::new()),
            building: Mutex::new(()),
            max_age: Duration::from_secs(SEARCH_SNAPSHOT_MAX_AGE_SECS),
        }
    }
}

impl Index {
    /// Drops a source's snapshot, and one being built now, so the next
    /// search rebuilds it.
    pub(crate) fn invalidate(&self, source: &SourceId) {
        self.slots().entry(source.clone()).or_default().invalidate();
    }

    /// Has the next search look again at the folders of `rels`, where the
    /// source changed.
    pub(crate) fn changed(&self, source: &SourceId, rels: &[Rel]) {
        let mut slots = self.slots();
        let slot = slots.entry(source.clone()).or_default();
        slot.stale.extend(
            rels.iter()
                .map(|rel| rel.parent().unwrap_or_else(Rel::root)),
        );
        if slot.stale.len() > STALE_MAX || slot.stale.contains(&Rel::root()) {
            slot.invalidate();
        }
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<SourceId, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `snapshot` is of the folder at `root`, and young enough.
    fn stands(&self, snapshot: &Snapshot, root: &Root) -> bool {
        snapshot.folder == root.identity() && snapshot.built.elapsed() < self.max_age
    }

    /// The snapshot kept of the folder at `root`, where nothing changed
    /// since.
    fn kept(&self, root: &Root) -> Option<Arc<Snapshot>> {
        let slots = self.slots();
        let slot = slots.get(root.source()).filter(|s| s.stale.is_empty())?;
        let snapshot = slot.snapshot.as_ref()?;
        self.stands(snapshot, root).then(|| Arc::clone(snapshot))
    }

    /// The snapshot of the source at `root`, built when missing or old, and
    /// updated where the source changed.
    fn snapshot(&self, ctx: &Ctx, root: &Root) -> Result<Arc<Snapshot>, FsError> {
        if let Some(snapshot) = self.kept(root) {
            return Ok(snapshot);
        }
        let _building = self.building.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(snapshot) = self.kept(root) {
            return Ok(snapshot);
        }
        // What changes from here on is told of the snapshot built here. A
        // request that fails leaves none, and the next scans the source.
        let (old, stale, dropped) = {
            let mut slots = self.slots();
            let slot = slots.entry(root.source().clone()).or_default();
            let stale = std::mem::take(&mut slot.stale);
            (slot.snapshot.take(), stale, slot.dropped)
        };
        let updated = match old.filter(|old| self.stands(old, root)) {
            Some(old) => old.updated(ctx, root, &stale)?,
            None => None,
        };
        let snapshot = Arc::new(match updated {
            Some(updated) => updated,
            None => Snapshot::of(ctx, root)?,
        });
        let mut slots = self.slots();
        let slot = slots.entry(root.source().clone()).or_default();
        if slot.dropped == dropped {
            slot.snapshot = Some(Arc::clone(&snapshot));
        }
        Ok(snapshot)
    }
}

/// What a search needs to know about its caller.
pub(crate) struct Caller<'a> {
    /// Whether the caller may list the item (both its Refs).
    pub(crate) may_list: &'a (dyn Fn(&Item) -> bool + Sync),
    /// Whether the caller may read a file's content at this Ref.
    pub(crate) may_read: &'a (dyn Fn(&Ref) -> bool + Sync),
}

/// Searches every source in `roots` for `query`, returning at most `limit`
/// results, best first, and whether it stopped early.
pub(crate) fn search(
    ctx: &Ctx,
    index: &Index,
    roots: &[Arc<Root>],
    query: &str,
    limit: usize,
    content: bool,
    caller: &Caller<'_>,
) -> Result<(Vec<Hit>, bool), FsError> {
    let query = fold(query);
    if query.is_empty() || limit == 0 {
        return Ok((Vec::new(), false));
    }
    let mut truncated = false;
    let mut snapshots = Vec::new();
    for root in roots {
        let snapshot = index.snapshot(ctx, root)?;
        truncated |= snapshot.truncated;
        snapshots.push((Arc::clone(root), snapshot));
    }
    let mut hits: Vec<Hit> = Vec::new();
    for (_, snapshot) in &snapshots {
        for indexed in &snapshot.items {
            let score = if indexed.name == query {
                1.0
            } else if indexed.name.starts_with(&query) {
                0.8
            } else if indexed.name.contains(&query) {
                0.6
            } else if indexed.text.iter().any(|t| t.contains(&query)) {
                0.4
            } else {
                continue;
            };
            if (caller.may_list)(&indexed.item) {
                hits.push(Hit {
                    item: indexed.item.clone(),
                    score,
                    matched: Match::Name,
                    snippet: None,
                    line: None,
                });
            }
        }
    }
    if content {
        truncated |= scan_contents(ctx, &snapshots, &query, limit, caller, &mut hits)?;
    }
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.item.target.cmp(&b.item.target))
    });
    if hits.len() > limit {
        hits.truncate(limit);
        truncated = true;
    }
    Ok((hits, truncated))
}

/// The agent folders of every source in `roots` whose card the caller may
/// list and read (`spec/format.md` §3.1), from the snapshots a search
/// uses and as fresh as they are, in Ref order, and whether a snapshot
/// stopped early or a source could not be read.
pub(crate) fn cards(
    ctx: &Ctx,
    index: &Index,
    roots: &[Arc<Root>],
    caller: &Caller<'_>,
) -> Result<(Vec<Item>, bool), FsError> {
    let mut truncated = false;
    let mut cards = Vec::new();
    for root in roots {
        // A source that cannot be read now adds no card and fails nothing.
        let snapshot = match index.snapshot(ctx, root) {
            Ok(snapshot) => snapshot,
            Err(FsError::Stopped(stop)) => return Err(FsError::Stopped(stop)),
            Err(_) => {
                truncated = true;
                continue;
            }
        };
        truncated |= snapshot.truncated;
        cards.extend(
            snapshot
                .items
                .iter()
                .map(|indexed| &indexed.item)
                .filter(|item| {
                    item.manifest.as_ref().is_some_and(|m| m.agent.is_some())
                        && (caller.may_list)(item)
                        && (caller.may_read)(&item.target)
                        && (caller.may_read)(&item.resolved)
                })
                .cloned(),
        );
    }
    cards.sort_by(|a, b| a.target.cmp(&b.target));
    Ok((cards, truncated))
}

/// The app folders of the source at `root`, where they resolve, from the
/// snapshot a search uses and as fresh as it is.
pub(crate) fn apps(ctx: &Ctx, index: &Index, root: &Root) -> Result<Vec<Rel>, FsError> {
    let snapshot = index.snapshot(ctx, root)?;
    let apps = snapshot.items.iter().map(|indexed| &indexed.item);
    Ok(apps
        .filter(|item| item.kind == ArtifactKind::App)
        .map(|item| item.resolved.rel().clone())
        .collect())
}

/// Adds content matches from the searchable files the caller may read,
/// most recently modified first, at most `ContentSearchMaxFiles` of them
/// and the first `ContentSearchMaxFileBytes` of each. True when it stopped
/// before reading every candidate.
fn scan_contents(
    ctx: &Ctx,
    snapshots: &[(Arc<Root>, Arc<Snapshot>)],
    query: &str,
    limit: usize,
    caller: &Caller<'_>,
    hits: &mut Vec<Hit>,
) -> Result<bool, FsError> {
    let mut candidates: Vec<(&Arc<Root>, &Item)> = snapshots
        .iter()
        .flat_map(|(root, snapshot)| snapshot.items.iter().map(move |i| (root, &i.item)))
        .filter(|(_, item)| {
            item.kind == ArtifactKind::File
                && item.file_kind.is_some_and(|k| k.is_searchable())
                && !hits.iter().any(|h| h.item.target == item.target)
                && (caller.may_list)(item)
                && (caller.may_read)(&item.target)
                && (caller.may_read)(&item.resolved)
        })
        .collect();
    candidates.sort_by(|a, b| {
        b.1.modified
            .cmp(&a.1.modified)
            .then_with(|| a.1.target.cmp(&b.1.target))
    });
    let max_files = as_usize::CONTENT_SEARCH_MAX_FILES;
    let mut stopped = candidates.len() > max_files;
    candidates.truncate(max_files);
    let Some(last) = limit.saturating_sub(hits.len()).checked_sub(1) else {
        return Ok(stopped || !candidates.is_empty());
    };
    // Files are taken in order, and each one taken is read: whichever
    // thread reads which, no file before the last match kept is left out.
    let next = AtomicUsize::new(0);
    let matches = AtomicUsize::new(0);
    let read = || -> Result<Vec<(usize, Hit)>, FsError> {
        let mut found = Vec::new();
        while matches.load(Ordering::Relaxed) <= last {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some((root, item)) = candidates.get(at) else {
                break;
            };
            if let Some(hit) = scan_content(ctx, root, item, query, caller)? {
                matches.fetch_add(1, Ordering::Relaxed);
                found.push((at, hit));
            }
        }
        Ok(found)
    };
    let mut found = std::thread::scope(|scope| {
        // A thread the system does not give leaves its files to the others.
        let others: Vec<_> = (1..READERS.min(candidates.len()))
            .filter_map(|_| {
                std::thread::Builder::new()
                    .name("artidir-search".to_owned())
                    .spawn_scoped(scope, read)
                    .ok()
            })
            .collect();
        let mut found = read()?;
        for other in others {
            found.extend(other.join().unwrap_or_else(|p| resume_unwind(p))?);
        }
        Ok::<_, FsError>(found)
    })?;
    found.sort_by_key(|(at, _)| *at);
    stopped |= found
        .get(last)
        .is_some_and(|(at, _)| at + 1 < candidates.len());
    hits.extend(found.into_iter().take(last + 1).map(|(_, hit)| hit));
    Ok(stopped)
}

/// The first line of the file `item` that holds `query`, as a match; none
/// when none does, or the file cannot be read now.
fn scan_content(
    ctx: &Ctx,
    root: &Root,
    item: &Item,
    query: &str,
    caller: &Caller<'_>,
) -> Result<Option<Hit>, FsError> {
    ctx.check()?;
    let allow = |resolved: &Ref| (caller.may_read)(resolved);
    let bytes = match store::read_prefix(
        ctx,
        root,
        item.target.rel(),
        CONTENT_SEARCH_MAX_FILE_BYTES,
        &allow,
    ) {
        Ok(bytes) => bytes,
        Err(store::StoreError::Fs(FsError::Stopped(stop))) => return Err(FsError::Stopped(stop)),
        Err(_) => return Ok(None),
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut folded = String::new();
    let found = text.lines().enumerate().find(|(_, line)| {
        folded.clear();
        fold_onto(&mut folded, line);
        folded.contains(query)
    });
    Ok(found.map(|(number, line)| Hit {
        item: item.clone(),
        score: 0.3,
        matched: Match::Content,
        snippet: Some(snippet(line)),
        line: u64::try_from(number + 1).ok(),
    }))
}

/// A line trimmed to at most `SNIPPET_MAX_BYTES`, on a character boundary.
fn snippet(line: &str) -> String {
    let line = line.trim();
    let mut end = line.len().min(SNIPPET_MAX_BYTES);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line[..end].to_owned()
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
