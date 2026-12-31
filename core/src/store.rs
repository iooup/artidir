//! `core/store`: bounded reads with `sha256:` revisions, the digest-guarded
//! replace, the no-clobber create, and delete (`spec/refs-and-storage.md`
//! §4–5, decision 15).
//!
//! Every operation opens its target through `core/fsroot`, asks `allow`
//! about the resolved Ref before a byte is read or written, and changes
//! files only while it holds the lock of the target's parent folder: an
//! in-process lock keyed by the folder's (device, inode) plus `flock`, so
//! every Ref that reaches the folder and every artidir process serialize
//! together. Under the lock it works on names inside that open folder and
//! never resolves a path again. Right before its change — the rename or
//! the unlink — a write tells its echo what it will leave, and it settles
//! that once it has succeeded or withdraws it (`spec/events.md` §3).

use crate::ctx::{Ctx, Stop};
use crate::fsroot::{self, Durability, FsError, OpenDir, OpenFile, Root, Staging};
use crate::limits::{self, Limit, WRITE_MAX_BYTES};
use crate::refs::{Ref, RefError, Rel};
use sha2::{Digest, Sha256};
use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read as _, Write as _};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// The mode of a file `create` makes: read and write for its owner,
/// read for others, as an editor under the usual umask would.
pub(crate) const NEW_FILE_MODE: u32 = 0o644;

/// The mode of a file of machine state that holds what others must not
/// read: read and write for its owner alone, as history's files.
pub(crate) const PRIVATE_FILE_MODE: u32 = 0o600;

/// A revision: `sha256:` and the lowercase hex SHA-256 of exact bytes
/// (`spec/refs-and-storage.md` §4).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Revision(String);

impl Revision {
    const PREFIX: &'static str = "sha256:";

    pub(crate) fn of(bytes: &[u8]) -> Revision {
        Revision::from_digest(&Sha256::digest(bytes))
    }

    /// The revision for a SHA-256 digest computed elsewhere.
    pub(crate) fn from_digest(digest: &[u8]) -> Revision {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(Revision::PREFIX.len() + 2 * digest.len());
        text.push_str(Revision::PREFIX);
        for byte in digest {
            text.push(char::from(HEX[usize::from(byte >> 4)]));
            text.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        Revision(text)
    }

    /// The 64 hex digits alone.
    pub(crate) fn hex(&self) -> &str {
        &self.0[Revision::PREFIX.len()..]
    }

    /// Accepts exactly `sha256:` and 64 lowercase hex digits.
    pub(crate) fn parse(text: &str) -> Option<Revision> {
        let hex = text.strip_prefix(Revision::PREFIX)?;
        let valid = hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        valid.then(|| Revision(text.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why a store operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StoreError {
    Fs(FsError),
    /// `allow` refused the resolved Ref (`forbidden`).
    Forbidden,
    /// A cap of `spec/limits.md` (`too_large`), by name.
    TooLarge {
        limit: Limit,
        actual: u64,
    },
    /// The base revision is stale (`conflict`): the current revision, and the
    /// current content when it is within `WriteMaxBytes`.
    Conflict {
        current: Revision,
        content: Option<Vec<u8>>,
    },
    /// The content check of §5.1 step 2 refused the write.
    Rejected(Rejection),
}

/// Why the content check of `spec/refs-and-storage.md` §5.1 step 2 refused
/// a write: a `.json` file in an app's `data/` that is not JSON or breaks
/// its mapped schema, or a file its app keeps read-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Rejection {
    /// `invalid_json`, at a byte offset.
    InvalidJson { offset: u64 },
    /// `schema_violation`: the JSON Pointer of the first failure and the
    /// keyword that failed.
    Schema { pointer: String, keyword: String },
    /// `forbidden`: the file's mapped schema is unavailable, or its app's
    /// manifest is ignored, so it is read-only.
    ReadOnly,
    /// `forbidden`: an answer in the outbox of an app that says only a
    /// window answers it, from an agent's door (`spec/format.md` §3.5).
    WindowOnly,
    /// The check could not read what it needs.
    Fs(FsError),
}

impl From<Rejection> for StoreError {
    fn from(rejection: Rejection) -> StoreError {
        StoreError::Rejected(rejection)
    }
}

/// The content check for a write's target, called with the Ref asked for
/// and, when it differs, the Ref resolved, before anything is written
/// (`spec/refs-and-storage.md` §5.1 step 2).
pub(crate) type Check<'a> = &'a dyn Fn(&Ref) -> Result<(), Rejection>;

/// A check of the bytes a write would leave at a Ref, for a writer that
/// learns them only as it writes, as a restore does.
pub(crate) type CheckBytes<'a> = &'a dyn Fn(&Ref, &[u8]) -> Result<(), Rejection>;

/// The check that accepts everything, for writes nothing narrows.
pub(crate) fn unchecked(_target: &Ref) -> Result<(), Rejection> {
    Ok(())
}

impl From<FsError> for StoreError {
    fn from(error: FsError) -> StoreError {
        StoreError::Fs(error)
    }
}

impl From<Stop> for StoreError {
    fn from(stop: Stop) -> StoreError {
        StoreError::Fs(FsError::Stopped(stop))
    }
}

/// The authority check for a resolved Ref, made before any byte moves
/// ([`capabilities.md` §2](../../spec/capabilities.md#2-check)).
pub(crate) type Allow<'a> = &'a dyn Fn(&Ref) -> bool;

/// A write the store made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Replace,
    Create,
    Delete,
}

/// What a durable write changed, for the activity log.
#[derive(Debug)]
pub(crate) struct Change<'a> {
    pub(crate) op: Op,
    pub(crate) target: &'a Ref,
    pub(crate) before: Option<&'a Revision>,
    pub(crate) after: Option<&'a Revision>,
    /// Whether history kept the previous bytes; none for a create.
    pub(crate) kept: Option<bool>,
}

/// Machine-local history (`spec/refs-and-storage.md` §8). A write never
/// fails because history does.
pub(crate) trait Keeper {
    /// Keeps `bytes`, the content a replace or delete is about to remove,
    /// before it goes. False when they could not be kept.
    fn keep(&self, ctx: &Ctx, bytes: &[u8], revision: &Revision) -> bool;
    /// Records a write once it is durable.
    fn record(&self, ctx: &Ctx, change: &Change<'_>);
}

/// A keeper that keeps nothing.
pub(crate) struct NoHistory;

impl Keeper for NoHistory {
    fn keep(&self, _ctx: &Ctx, _bytes: &[u8], _revision: &Revision) -> bool {
        false
    }

    fn record(&self, _ctx: &Ctx, _change: &Change<'_>) {}
}

/// Who learns of a write's change before it is made, so that a window that
/// sees the change waits for the write to end (`spec/events.md` §3).
pub(crate) trait Echo {
    /// The change that leaves `after` at `target`, none for a delete, is
    /// about to be made: called under the lock of the target's folder,
    /// right before the rename or the unlink. The write settles what this
    /// returns once it has succeeded; dropped unsettled — the write failed
    /// or stopped, before or after its change — it is withdrawn.
    fn expect<'e>(&'e self, target: &Ref, after: Option<&Revision>) -> Box<dyn Expected + 'e>;
}

/// A change an [`Echo`] learned of before it was made.
pub(crate) trait Expected {
    /// The write succeeded: its change is made, durable, and recorded.
    fn settle(self: Box<Self>);
}

/// An echo that learns of nothing, for writes no subscriber is told of as
/// the core's own: machine state, diagnostics, a seed.
pub(crate) struct NoEcho;

impl Echo for NoEcho {
    fn expect<'e>(&'e self, _target: &Ref, _after: Option<&Revision>) -> Box<dyn Expected + 'e> {
        Box::new(NoEcho)
    }
}

impl Expected for NoEcho {
    fn settle(self: Box<Self>) {}
}

/// Bytes read and their revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Read {
    pub(crate) bytes: Vec<u8>,
    pub(crate) revision: Revision,
    pub(crate) resolved: Ref,
}

/// A durable write's new revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) revision: Revision,
    pub(crate) resolved: Ref,
}

/// Reads a regular file of at most `max` bytes.
pub(crate) fn read(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    max: Limit,
    allow: Allow<'_>,
) -> Result<Read, StoreError> {
    read_in(ctx, root, None, rel, max, allow)
}

/// Has the system bring the content of the file at `rel`, when it is not on
/// this machine, for a [`read`] with the same `max` and `allow`: a file
/// that read would refuse is refused before the system is asked for it
/// (`spec/refs-and-storage.md` §3).
pub(crate) fn download(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    max: Limit,
    allow: Allow<'_>,
) -> Result<(), StoreError> {
    let seen = root.stat(ctx, rel)?;
    if !allow(&seen.resolved) {
        return Err(StoreError::Forbidden);
    }
    if seen.size > max.value {
        return Err(StoreError::TooLarge {
            limit: max,
            actual: seen.size,
        });
    }
    Ok(root.download(ctx, &seen)?)
}

/// Opens the file at `rel`: by its name in `folder` when the caller holds
/// open the folder that `rel`'s parent reached (`Root::open_file_in`), else
/// from the root.
fn open_at(
    ctx: &Ctx,
    root: &Root,
    folder: Option<&OpenDir>,
    rel: &Rel,
) -> Result<OpenFile, FsError> {
    match folder {
        Some(folder) => root.open_file_in(ctx, folder, rel),
        None => root.open_file(ctx, rel),
    }
}

/// [`read`], by its name in `folder` when the caller holds open the folder
/// that `rel`'s parent reached, as a walk gives it: what it answers does
/// not change, and no folder above the file is resolved again.
pub(crate) fn read_in(
    ctx: &Ctx,
    root: &Root,
    folder: Option<&OpenDir>,
    rel: &Rel,
    max: Limit,
    allow: Allow<'_>,
) -> Result<Read, StoreError> {
    let open = open_at(ctx, root, folder, rel)?;
    if !allow(&open.meta.resolved) {
        return Err(StoreError::Forbidden);
    }
    let bytes = read_bounded(ctx, &open, max)?;
    Ok(Read {
        revision: Revision::of(&bytes),
        bytes,
        resolved: open.meta.resolved,
    })
}

/// Waits for each write the core is making in the folder at `rel`, and
/// makes none; true once no write of the core can be in it. A write
/// changes its file and records the change while it holds that folder's
/// lock, so once this has held the lock, every change read in the folder
/// before it is in history: a read of the past reads the disk first, then
/// this, then history (`spec/refs-and-storage.md` §8). A folder no longer there holds no
/// write, nor one on a volume that takes no lock (`ENOTSUP`), since a
/// write takes that lock first. Any other failure to open the folder or
/// take its lock is false: a write may hold the lock, and what the folder
/// held is not known. Only a stop is an error.
pub(crate) fn settle(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<bool, StoreError> {
    let dir = match root.open_dir(ctx, rel) {
        Ok(dir) => dir,
        Err(FsError::Stopped(stop)) => return Err(FsError::Stopped(stop).into()),
        Err(FsError::NotFound | FsError::NotAFolder) => return Ok(true),
        Err(_) => return Ok(false),
    };
    match lock(ctx, dir) {
        Ok(held) => {
            drop(held);
            Ok(true)
        }
        Err(StoreError::Fs(FsError::Stopped(stop))) => Err(FsError::Stopped(stop).into()),
        Err(StoreError::Fs(FsError::Io(io::ErrorKind::Unsupported))) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// The revision and size of a regular file of any size, digested as it
/// streams, for listings that name a revision without returning content.
pub(crate) fn revision_of(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    allow: Allow<'_>,
) -> Result<(Revision, u64), StoreError> {
    let (revision, size, _) = open_known(ctx, root, None, rel, allow)?.digest(ctx)?;
    Ok((revision, size))
}

/// What listings learned of files that stayed as they were — a file's
/// digest, or a JSON data file's state — by the file it was learned of:
/// its resolved Ref, device and inode, size, and time, and, for what was
/// judged against more than the bytes, the revision of that (its basis).
/// A file replaced, rewritten, or touched is another key, and so is one
/// judged against anything else, so a file that stays as it is is not
/// read again each time a listing names it (`catalog.agents`,
/// `app.state`). A file whose time is unknown is read each time, and what
/// is learned of bytes of another size than the file had when it opened is
/// not kept. Bounded: past `MAX` it forgets what it knew and starts again
/// (`spec/refs-and-storage.md` §4).
pub(crate) struct Known<V> {
    known: Mutex<HashMap<KnownKey, V>>,
    computed: AtomicU64,
}

/// What a file's digest was ([`revision_of_known`]).
pub(crate) type Digests = Known<Revision>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct KnownKey {
    file: Ref,
    identity: (u64, u64),
    size: u64,
    modified: SystemTime,
    basis: Option<Revision>,
}

impl<V: Clone> Known<V> {
    const MAX: usize = 4096;

    pub(crate) fn new() -> Known<V> {
        Known {
            known: Mutex::new(HashMap::new()),
            computed: AtomicU64::new(0),
        }
    }

    /// How many times what was asked was not known already.
    #[cfg(test)]
    pub(crate) fn computed(&self) -> u64 {
        self.computed.load(Ordering::Relaxed)
    }

    /// Forgets everything, as a process that just started knows nothing.
    #[cfg(test)]
    pub(crate) fn forget(&self) {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn known(&self, key: &KnownKey) -> Option<V> {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    fn keep(&self, key: KnownKey, value: V) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if known.len() >= Self::MAX {
            known.clear();
        }
        known.insert(key, value);
    }
}

/// A regular file open for a listing that names what it learns of it — its
/// revision, a JSON file's state — and may know it already of the same
/// file unchanged ([`Known`]). `allow` accepted where it resolved.
pub(crate) struct Opened {
    open: OpenFile,
}

/// Opens the file at `rel`, in `folder` when the caller holds open the
/// folder that `rel`'s parent reached, as [`read_in`] does, and asks
/// `allow` about where it resolved before anything is known of it.
pub(crate) fn open_known(
    ctx: &Ctx,
    root: &Root,
    folder: Option<&OpenDir>,
    rel: &Rel,
    allow: Allow<'_>,
) -> Result<Opened, StoreError> {
    let open = open_at(ctx, root, folder, rel)?;
    if !allow(&open.meta.resolved) {
        return Err(StoreError::Forbidden);
    }
    Ok(Opened { open })
}

impl Opened {
    pub(crate) fn resolved(&self) -> &Ref {
        &self.open.meta.resolved
    }

    /// What [`Known`] holds of this file as it opened, judged against
    /// `basis`; none when its time is unknown.
    fn key(&self, basis: Option<&Revision>) -> Option<KnownKey> {
        let meta = &self.open.meta;
        meta.modified.map(|modified| KnownKey {
            file: meta.resolved.clone(),
            identity: meta.identity,
            size: meta.size,
            modified,
            basis: basis.cloned(),
        })
    }

    /// What `known` holds of this file unchanged, judged against `basis`.
    pub(crate) fn known<V: Clone>(&self, known: &Known<V>, basis: Option<&Revision>) -> Option<V> {
        let found = self.key(basis).and_then(|key| known.known(&key));
        if found.is_none() {
            known.computed.fetch_add(1, Ordering::Relaxed);
        }
        found
    }

    /// Its bytes, at most `max`, and their revision, as [`read`] reads
    /// them; and what keeps what is learned of them.
    pub(crate) fn read(self, ctx: &Ctx, max: Limit) -> Result<(Read, Keep), StoreError> {
        let bytes = read_bounded(ctx, &self.open, max)?;
        let keep = self.keep(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        let read = Read {
            revision: Revision::of(&bytes),
            bytes,
            resolved: self.open.meta.resolved,
        };
        Ok((read, keep))
    }

    /// Its revision and size, digested as it streams, as [`revision_of`]
    /// digests it; and what keeps the revision.
    fn digest(self, ctx: &Ctx) -> Result<(Revision, u64, Keep), StoreError> {
        ctx.check()?;
        let mut hashing = Hashing {
            inner: &mut std::io::sink(),
            digest: Sha256::new(),
        };
        let size = std::io::copy(&mut &self.open.file, &mut hashing).map_err(FsError::from)?;
        let revision = Revision::from_digest(&hashing.digest.finalize());
        Ok((revision, size, self.keep(size)))
    }

    /// What keeps what is learned of `size` bytes of this file: nothing
    /// when they are not the size it had when it opened.
    fn keep(&self, size: u64) -> Keep {
        Keep {
            key: self.key(None).filter(|key| key.size == size),
        }
    }
}

/// What keeps what was learned of the bytes of an [`Opened`] file in a
/// [`Known`]: nothing when the bytes were not the size the file had when
/// it opened, or its time is unknown.
pub(crate) struct Keep {
    key: Option<KnownKey>,
}

impl Keep {
    /// Keeps `value`, learned of the bytes judged against `basis`.
    pub(crate) fn keep<V: Clone>(self, known: &Known<V>, basis: Option<&Revision>, value: V) {
        if let Some(mut key) = self.key {
            key.basis = basis.cloned();
            known.keep(key, value);
        }
    }
}

/// The revision and size of a regular file, as `revision_of` digests it,
/// or as `digests` knows it of the same file unchanged. A file whose time
/// is unknown is digested each time.
pub(crate) fn revision_of_known(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    allow: Allow<'_>,
    digests: &Digests,
) -> Result<(Revision, u64), StoreError> {
    revision_of_known_in(ctx, root, None, rel, allow, digests)
}

/// [`revision_of_known`], by its name in `folder` when the caller holds
/// open the folder that `rel`'s parent reached, as [`read_in`] reads it.
pub(crate) fn revision_of_known_in(
    ctx: &Ctx,
    root: &Root,
    folder: Option<&OpenDir>,
    rel: &Rel,
    allow: Allow<'_>,
    digests: &Digests,
) -> Result<(Revision, u64), StoreError> {
    let opened = open_known(ctx, root, folder, rel, allow)?;
    if let Some(revision) = opened.known(digests, None) {
        return Ok((revision, opened.open.meta.size));
    }
    let (revision, size, keep) = opened.digest(ctx)?;
    keep.keep(digests, None, revision.clone());
    Ok((revision, size))
}

/// Reads at most the first `max` bytes of a regular file, for scans that
/// skip the rest (a content search).
pub(crate) fn read_prefix(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    max: u64,
    allow: Allow<'_>,
) -> Result<Vec<u8>, StoreError> {
    let open = root.open_file(ctx, rel)?;
    if !allow(&open.meta.resolved) {
        return Err(StoreError::Forbidden);
    }
    ctx.check()?;
    let mut bytes = Vec::with_capacity(usize::try_from(open.meta.size.min(max)).unwrap_or(0));
    (&open.file)
        .take(max)
        .read_to_end(&mut bytes)
        .map_err(FsError::from)?;
    Ok(bytes)
}

/// Replaces an existing file whose current revision is `base`
/// (`spec/refs-and-storage.md` §5.1).
pub(crate) fn replace(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    base: &Revision,
    allow: Allow<'_>,
    keeper: &dyn Keeper,
) -> Result<Written, StoreError> {
    let guards = Guards {
        allow,
        check: &unchecked,
        keeper,
        echo: &NoEcho,
    };
    replace_checked(ctx, root, rel, content, base, guards)
}

/// What a write is held to, who keeps what it removes, and who learns of
/// it first: `allow` for each Ref it opens or makes, `check` for what it
/// leaves there (§5.1 step 2), `keeper` for the bytes it replaces and the
/// record of the change, and `echo` for the change before it is made.
#[derive(Clone, Copy)]
pub(crate) struct Guards<'a> {
    pub(crate) allow: Allow<'a>,
    pub(crate) check: Check<'a>,
    pub(crate) keeper: &'a dyn Keeper,
    pub(crate) echo: &'a dyn Echo,
}

/// `replace`, with the content check of §5.1 step 2 on the target.
pub(crate) fn replace_checked(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    base: &Revision,
    guards: Guards<'_>,
) -> Result<Written, StoreError> {
    replace_flushing(ctx, root, rel, content, base, guards, Durability::Ordered)
}

/// `replace`, flushing the temporary file to `temp_flush` before the
/// rename. §5.1 asks only for `Ordered`, since a full flush of the folder
/// follows; `docs/performance.md` compares it with `Full`.
fn replace_flushing(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    base: &Revision,
    guards: Guards<'_>,
    temp_flush: Durability,
) -> Result<Written, StoreError> {
    let Guards {
        allow,
        check,
        keeper,
        echo,
    } = guards;
    within_write_cap(content)?;
    let target = landing_existing(ctx, root, rel, allow, check)?;
    let (locked, name) = lock_parent(ctx, root, &target)?;
    let dir = locked.dir();
    let current = dir.open_file(ctx, name)?;
    let bytes = read_bounded(ctx, &current, limits::READ)?;
    let before = Revision::of(&bytes);
    if &before != base {
        return Err(conflict(before, bytes, true));
    }
    let after = Revision::of(content);
    let temp = Temp::write(ctx, dir, content, current.meta.mode, Some(temp_flush))?;
    let kept = keeper.keep(ctx, &bytes, &before);
    let expected = echo.expect(&target, Some(&after));
    dir.rename(ctx, temp.name(), name)?;
    temp.published();
    #[cfg(test)]
    changed(&target)?;
    flush_changed(dir)?;
    keeper.record(
        ctx,
        &Change {
            op: Op::Replace,
            target: &target,
            before: Some(&before),
            after: Some(&after),
            kept: Some(kept),
        },
    );
    expected.settle();
    Ok(Written {
        revision: after,
        resolved: target,
    })
}

/// Creates a file that must not exist (`spec/refs-and-storage.md` §5.2).
/// With `data`, an app's `data/` folder containing `rel`, the missing
/// folders from `data/` down to the file are created first.
pub(crate) fn create(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    data: Option<&Rel>,
    allow: Allow<'_>,
    keeper: &dyn Keeper,
) -> Result<Written, StoreError> {
    let guards = Guards {
        allow,
        check: &unchecked,
        keeper,
        echo: &NoEcho,
    };
    create_checked(ctx, root, rel, content, Folders { data, allow }, guards)
}

/// The folders a create may make: those between an app's `data/`
/// (included) and the file, each only when `allow` accepts it.
#[derive(Clone, Copy)]
pub(crate) struct Folders<'a> {
    pub(crate) data: Option<&'a Rel>,
    pub(crate) allow: Allow<'a>,
}

impl Folders<'_> {
    /// No folder is made.
    pub(crate) const NONE: Folders<'static> = Folders {
        data: None,
        allow: &|_| false,
    };
}

/// `create`, with the content check of §5.1 step 2 on the target, made
/// before any folder is created; the guards' `allow` is for the file, and
/// `folders` says which folders may be made on the way.
pub(crate) fn create_checked(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    folders: Folders<'_>,
    guards: Guards<'_>,
) -> Result<Written, StoreError> {
    create_in_mode(ctx, root, rel, content, folders, guards, NEW_FILE_MODE)
}

/// `create` of a file only its owner reads and writes
/// (`PRIVATE_FILE_MODE`), making no folder; a replace keeps the mode. As
/// `create`'s, its change is told to no echo: it is machine state's.
pub(crate) fn create_private(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    allow: Allow<'_>,
    keeper: &dyn Keeper,
) -> Result<Written, StoreError> {
    let guards = Guards {
        allow,
        check: &unchecked,
        keeper,
        echo: &NoEcho,
    };
    create_in_mode(
        ctx,
        root,
        rel,
        content,
        Folders::NONE,
        guards,
        PRIVATE_FILE_MODE,
    )
}

fn create_in_mode(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    folders: Folders<'_>,
    guards: Guards<'_>,
    mode: u32,
) -> Result<Written, StoreError> {
    let Guards {
        allow,
        check,
        keeper,
        echo,
    } = guards;
    within_write_cap(content)?;
    let (parent, name, requested) = new_file(root, rel)?;
    check(&requested)?;
    if let Some(data) = folders.data {
        ensure_folders(ctx, root, data, &parent, folders.allow)?;
    }
    let dir = root.open_dir(ctx, &parent)?;
    let target = landing_in(dir.resolved(), name, &requested, allow, check)?;
    let locked = lock(ctx, dir)?;
    let dir = locked.dir();
    let after = Revision::of(content);
    let temp = Temp::write(ctx, dir, content, mode, Some(Durability::Ordered))?;
    let expected = echo.expect(&target, Some(&after));
    dir.rename_no_replace(ctx, temp.name(), name)?;
    temp.published();
    #[cfg(test)]
    changed(&target)?;
    flush_changed(dir)?;
    keeper.record(
        ctx,
        &Change {
            op: Op::Create,
            target: &target,
            before: None,
            after: Some(&after),
            kept: None,
        },
    );
    expected.settle();
    Ok(Written {
        revision: after,
        resolved: target,
    })
}

/// Deletes a regular file whose current revision is `base`
/// (`spec/refs-and-storage.md` §5.5). Returns the resolved Ref deleted.
#[cfg(test)]
pub(crate) fn delete(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    base: &Revision,
    allow: Allow<'_>,
    keeper: &dyn Keeper,
) -> Result<Ref, StoreError> {
    let guards = Guards {
        allow,
        check: &unchecked,
        keeper,
        echo: &NoEcho,
    };
    delete_checked(ctx, root, rel, base, guards)
}

/// `delete`, refusing a file that `check` keeps read-only.
pub(crate) fn delete_checked(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    base: &Revision,
    guards: Guards<'_>,
) -> Result<Ref, StoreError> {
    let Guards {
        allow,
        check,
        keeper,
        echo,
    } = guards;
    let target = landing_existing(ctx, root, rel, allow, check)?;
    let (locked, name) = lock_parent(ctx, root, &target)?;
    let dir = locked.dir();
    let current = dir.open_file(ctx, name)?;
    let bytes = read_bounded(ctx, &current, limits::READ)?;
    let before = Revision::of(&bytes);
    if &before != base {
        return Err(conflict(before, bytes, false));
    }
    let kept = keeper.keep(ctx, &bytes, &before);
    let expected = echo.expect(&target, None);
    dir.remove_file(ctx, name)?;
    #[cfg(test)]
    changed(&target)?;
    flush_changed(dir)?;
    keeper.record(
        ctx,
        &Change {
            op: Op::Delete,
            target: &target,
            before: Some(&before),
            after: None,
            kept: Some(kept),
        },
    );
    expected.settle();
    Ok(target)
}

/// Where a replace or a delete of the file at `rel` lands, judged as
/// each is before any byte moves: the content check on the Ref asked for,
/// the file resolved, `allow` on it, and the check again where it
/// resolves elsewhere.
fn landing_existing(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    allow: Allow<'_>,
    check: Check<'_>,
) -> Result<Ref, StoreError> {
    let requested = Ref::new(root.source().clone(), rel.clone());
    check(&requested)?;
    let target = root.open_file(ctx, rel)?.meta.resolved;
    if !allow(&target) {
        return Err(StoreError::Forbidden);
    }
    if target != requested {
        check(&target)?;
    }
    Ok(target)
}

/// A new file's folder and name, and the Ref asked for.
fn new_file<'r>(root: &Root, rel: &'r Rel) -> Result<(Rel, &'r str, Ref), StoreError> {
    let (Some(parent), Some(name)) = (rel.parent(), rel.name()) else {
        return Err(FsError::Exists.into());
    };
    Ok((parent, name, Ref::new(root.source().clone(), rel.clone())))
}

/// Where a create of `name` in the folder that resolves to `parent`
/// lands: `allow` on it, and the content check where it resolves to
/// another Ref than the one asked for.
fn landing_in(
    parent: &Ref,
    name: &str,
    requested: &Ref,
    allow: Allow<'_>,
    check: Check<'_>,
) -> Result<Ref, StoreError> {
    let target = parent.join(name).map_err(unaddressable)?;
    if !allow(&target) {
        return Err(StoreError::Forbidden);
    }
    if target != *requested {
        check(&target)?;
    }
    Ok(target)
}

/// A write judged and not made, as a proposal is (decision 50): where it
/// would land, and the bytes there now, with their revision; none for a
/// create, where nothing is.
#[derive(Debug)]
pub(crate) struct Judged {
    pub(crate) target: Ref,
    pub(crate) current: Option<(Vec<u8>, Revision)>,
}

/// A replace of `rel` with `content`, judged by the steps `replace_checked`
/// takes before it locks — the write cap, the content check, `allow` where
/// the file resolves — and the bytes there now read; nothing is written.
/// The caller compares the revision it is guarded by.
pub(crate) fn judge_replace(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    allow: Allow<'_>,
    check: Check<'_>,
) -> Result<Judged, StoreError> {
    within_write_cap(content)?;
    let target = landing_existing(ctx, root, rel, allow, check)?;
    let current = current_of(ctx, root, &target)?;
    Ok(Judged {
        target,
        current: Some(current),
    })
}

/// A delete of `rel`, judged as `delete_checked` judges it before it
/// locks; nothing is removed.
pub(crate) fn judge_delete(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    allow: Allow<'_>,
    check: Check<'_>,
) -> Result<Judged, StoreError> {
    let target = landing_existing(ctx, root, rel, allow, check)?;
    let current = current_of(ctx, root, &target)?;
    Ok(Judged {
        target,
        current: Some(current),
    })
}

/// A create of `rel` with `content`, judged as `create_checked` judges it:
/// the write cap, the content check, each folder it would make between an
/// app's `data/` and the file judged as `ensure_folders` judges it and
/// none made, `allow` where the file lands, and nothing there already.
pub(crate) fn judge_create(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    content: &[u8],
    folders: Folders<'_>,
    allow: Allow<'_>,
    check: Check<'_>,
) -> Result<Judged, StoreError> {
    within_write_cap(content)?;
    let (parent, name, requested) = new_file(root, rel)?;
    check(&requested)?;
    let (resolved, exists) = match folders.data {
        Some(data) => plan_folders(ctx, root, data, &parent, folders.allow)?,
        None => (root.open_dir(ctx, &parent)?.resolved().clone(), true),
    };
    let target = landing_in(&resolved, name, &requested, allow, check)?;
    if exists && root.open_dir(ctx, resolved.rel())?.holds(ctx, name)? {
        return Err(FsError::Exists.into());
    }
    Ok(Judged {
        target,
        current: None,
    })
}

/// The bytes of the file at `target`, as resolved, and their revision.
fn current_of(ctx: &Ctx, root: &Root, target: &Ref) -> Result<(Vec<u8>, Revision), StoreError> {
    let open = root.open_file(ctx, target.rel())?;
    if &open.meta.resolved != target {
        return Err(StoreError::Forbidden);
    }
    let bytes = read_bounded(ctx, &open, limits::READ)?;
    let revision = Revision::of(&bytes);
    Ok((bytes, revision))
}

/// What a stale guard answers: `conflict`, with the current revision and,
/// when asked and within `WriteMaxBytes`, the current bytes.
pub(crate) fn stale(current: Revision, bytes: Vec<u8>, with_content: bool) -> StoreError {
    conflict(current, bytes, with_content)
}

/// Flushes `dir` durably once a rename or an unlink has changed it: the
/// flush that makes a write durable (`spec/refs-and-storage.md` §5.1 step
/// 6). The change is made, so the request's context no longer stops the
/// write: the flush runs, the write is recorded, and its caller is
/// answered. A write that is stopped is stopped before its change, where it
/// changes nothing, and never between the change and its answer, where it
/// would say that it stopped and leave the change unrecorded. A flush that
/// fails is still an error: the change is not known to be durable.
fn flush_changed(dir: &OpenDir) -> Result<(), StoreError> {
    dir.sync(&Ctx::background(), Durability::Full)?;
    Ok(())
}

/// Refuses content above `WriteMaxBytes` with `too_large`.
pub(crate) fn within_write_cap(content: &[u8]) -> Result<(), StoreError> {
    let actual = u64::try_from(content.len()).unwrap_or(u64::MAX);
    if actual > WRITE_MAX_BYTES {
        return Err(StoreError::TooLarge {
            limit: limits::WRITE,
            actual,
        });
    }
    Ok(())
}

fn conflict(current: Revision, bytes: Vec<u8>, with_content: bool) -> StoreError {
    let fits = u64::try_from(bytes.len()).is_ok_and(|len| len <= WRITE_MAX_BYTES);
    StoreError::Conflict {
        current,
        content: (with_content && fits).then_some(bytes),
    }
}

/// Reads an open file's bytes, refusing more than `max`, including bytes
/// that arrived after it was opened.
pub(crate) fn read_bounded(ctx: &Ctx, open: &OpenFile, max: Limit) -> Result<Vec<u8>, StoreError> {
    if open.meta.size > max.value {
        return Err(StoreError::TooLarge {
            limit: max,
            actual: open.meta.size,
        });
    }
    ctx.check()?;
    let mut bytes = Vec::with_capacity(usize::try_from(open.meta.size).unwrap_or(0));
    (&open.file)
        .take(max.value.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(FsError::from)?;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > max.value {
        return Err(StoreError::TooLarge { limit: max, actual });
    }
    Ok(bytes)
}

/// A resolved folder too long to hold a name cannot be addressed.
fn unaddressable(_: RefError) -> StoreError {
    StoreError::Forbidden
}

/// Locks the parent folder of a resolved file and returns its name there.
/// A folder that no longer resolves where the file did is `Forbidden`.
fn lock_parent<'r>(
    ctx: &Ctx,
    root: &Root,
    target: &'r Ref,
) -> Result<(DirLock, &'r str), StoreError> {
    let (Some(parent), Some(name)) = (target.rel().parent(), target.rel().name()) else {
        return Err(FsError::IsFolder.into());
    };
    let dir = root.open_dir(ctx, &parent)?;
    if dir.resolved().rel() != &parent {
        return Err(StoreError::Forbidden);
    }
    Ok((lock(ctx, dir)?, name))
}

/// Creates the missing folders from `data` down to `parent`, each with a
/// no-clobber `mkdir` after `allow` accepts it, and at most
/// `DataMaxDepth` levels below `data`.
fn ensure_folders(
    ctx: &Ctx,
    root: &Root,
    data: &Rel,
    parent: &Rel,
    allow: Allow<'_>,
) -> Result<(), StoreError> {
    if !parent.is_within(data) {
        return Err(StoreError::Forbidden);
    }
    let above = data.segments().count();
    let depth = u64::try_from(parent.segments().count() - above).unwrap_or(u64::MAX);
    if depth > limits::DATA_DEPTH.value {
        return Err(StoreError::TooLarge {
            limit: limits::DATA_DEPTH,
            actual: depth,
        });
    }
    ensure_folder(ctx, root, data, allow)?;
    let mut folder = data.clone();
    for segment in parent.segments().skip(above) {
        folder = folder.join(segment).map_err(|_| StoreError::Forbidden)?;
        ensure_folder(ctx, root, &folder, allow)?;
    }
    Ok(())
}

/// What `ensure_folders` would make from `data` down to `parent`, judged
/// as it judges each — within `data`, at most `DataMaxDepth` levels, and
/// `allow` on each folder it would make — and none made: the folder the
/// file would land in, as it would resolve, and whether it is there now.
fn plan_folders(
    ctx: &Ctx,
    root: &Root,
    data: &Rel,
    parent: &Rel,
    allow: Allow<'_>,
) -> Result<(Ref, bool), StoreError> {
    if !parent.is_within(data) {
        return Err(StoreError::Forbidden);
    }
    let above = data.segments().count();
    let depth = u64::try_from(parent.segments().count() - above).unwrap_or(u64::MAX);
    if depth > limits::DATA_DEPTH.value {
        return Err(StoreError::TooLarge {
            limit: limits::DATA_DEPTH,
            actual: depth,
        });
    }
    let mut folder = data.clone();
    let mut at = plan_folder(ctx, root, &folder, None, allow)?;
    for segment in parent.segments().skip(above) {
        folder = folder.join(segment).map_err(|_| StoreError::Forbidden)?;
        let planned = (!at.1).then_some(&at.0);
        at = plan_folder(ctx, root, &folder, planned, allow)?;
    }
    Ok(at)
}

/// One folder `ensure_folder` would make, judged as it judges it: the
/// folder as it resolves and true when it is there; else as it would be
/// made — in `above`, the folder planned above it, if any — once `allow`
/// accepts it, and false.
fn plan_folder(
    ctx: &Ctx,
    root: &Root,
    folder: &Rel,
    above: Option<&Ref>,
    allow: Allow<'_>,
) -> Result<(Ref, bool), StoreError> {
    let (Some(up), Some(name)) = (folder.parent(), folder.name()) else {
        return Err(FsError::NotFound.into());
    };
    let made = match above {
        Some(above) => above.join(name).map_err(unaddressable)?,
        None => match root.open_dir(ctx, folder) {
            Ok(dir) => return Ok((dir.resolved().clone(), true)),
            Err(FsError::NotFound) => root
                .open_dir(ctx, &up)?
                .resolved()
                .join(name)
                .map_err(unaddressable)?,
            Err(error) => return Err(error.into()),
        },
    };
    if !allow(&made) {
        return Err(StoreError::Forbidden);
    }
    Ok((made, false))
}

/// Makes the folder `folder`, whose parent exists, with a no-clobber
/// `mkdir` after `allow` accepts it, and orders it before later writes; a
/// folder already there is left as it is.
pub(crate) fn ensure_folder(
    ctx: &Ctx,
    root: &Root,
    folder: &Rel,
    allow: Allow<'_>,
) -> Result<(), StoreError> {
    match root.open_dir(ctx, folder) {
        Ok(_) => return Ok(()),
        Err(FsError::NotFound) => {}
        Err(error) => return Err(error.into()),
    }
    let (Some(up), Some(name)) = (folder.parent(), folder.name()) else {
        return Err(FsError::NotFound.into());
    };
    let above = root.open_dir(ctx, &up)?;
    let made = above.resolved().join(name).map_err(unaddressable)?;
    if !allow(&made) {
        return Err(StoreError::Forbidden);
    }
    match above.create_dir(ctx, name) {
        Ok(()) | Err(FsError::Exists) => {}
        Err(error) => return Err(error.into()),
    }
    above.sync(ctx, Durability::Ordered)?;
    Ok(())
}

/// A new folder tree staged under a hidden temporary name in `parent` and
/// published whole with a no-replace rename (`spec/refs-and-storage.md`
/// §5.2): what `app.create`, a seed, and a scaffold make. It is removed
/// unless it is published. Its callers bound what they add to it:
/// `app.create` by its caps before it stages, the others by their embedded
/// files.
pub(crate) struct Stage<'d> {
    parent: &'d OpenDir,
    name: String,
    top: Staging,
    published: bool,
}

impl<'d> Stage<'d> {
    /// Starts a stage in `parent`.
    pub(crate) fn new(ctx: &Ctx, parent: &'d OpenDir) -> Result<Stage<'d>, StoreError> {
        for _ in 0..Temp::ATTEMPTS {
            let name = temp_name();
            match parent.create_staging(ctx, &name) {
                Ok(top) => {
                    return Ok(Stage {
                        parent,
                        name,
                        top,
                        published: false,
                    });
                }
                Err(FsError::Exists) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(FsError::Exists.into())
    }

    /// The staged folder that will hold `rel`, created as needed.
    fn folder_of(&self, ctx: &Ctx, rel: &Rel) -> Result<Staging, StoreError> {
        let segments: Vec<&str> = rel.segments().collect();
        let (_, folders) = segments.split_last().ok_or(FsError::InvalidName)?;
        let mut folder = self.top.again(ctx)?;
        for segment in folders {
            folder = folder.folder(ctx, segment)?;
        }
        Ok(folder)
    }

    /// Adds the file `rel` with `content`; `Exists` if it is there already.
    pub(crate) fn add(&mut self, ctx: &Ctx, rel: &Rel, content: &[u8]) -> Result<(), StoreError> {
        let name = rel.name().ok_or(FsError::InvalidName)?;
        let mut file = self
            .folder_of(ctx, rel)?
            .create_file(ctx, name, NEW_FILE_MODE)?;
        file.write_all(content).map_err(FsError::from)?;
        fsroot::sync(ctx, &file, Durability::Ordered)?;
        Ok(())
    }

    /// Publishes the stage under the first of `names` that is free and that
    /// `allow` accepts, never replacing anything, and flushes the parent.
    /// Returns the name used; `Exists` when every name is taken.
    pub(crate) fn publish(
        mut self,
        ctx: &Ctx,
        names: impl IntoIterator<Item = String>,
        allow: Allow<'_>,
    ) -> Result<String, StoreError> {
        self.top.sync(ctx, Durability::Ordered)?;
        for name in names {
            let target = self.parent.resolved().join(&name).map_err(unaddressable)?;
            if !allow(&target) {
                return Err(StoreError::Forbidden);
            }
            match self.parent.rename_no_replace(ctx, &self.name, &name) {
                Ok(()) => {
                    self.published = true;
                    flush_changed(self.parent)?;
                    return Ok(name);
                }
                Err(FsError::Exists) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(FsError::Exists.into())
    }
}

/// A writer that digests what passes through it.
struct Hashing<'w, W> {
    inner: &'w mut W,
    digest: Sha256,
}

impl<W: std::io::Write> std::io::Write for Hashing<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(bytes)?;
        self.digest.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if !self.published {
            // Our own staging folder; a failure leaves it for `artidir doctor`.
            let _ = self.parent.remove_staging(&Ctx::background(), &self.name);
        }
    }
}

/// A temporary file written in a folder and removed unless it is published
/// by a rename.
pub(crate) struct Temp<'d> {
    dir: &'d OpenDir,
    name: String,
    published: bool,
}

impl<'d> Temp<'d> {
    /// Tries this many random names before giving up.
    const ATTEMPTS: usize = 8;

    /// Writes `content` to a new temporary file with `mode` and flushes it
    /// to `durability`: `Ordered` before a rename that must follow it
    /// (§5.1 step 5), none for history (§8).
    pub(crate) fn write(
        ctx: &Ctx,
        dir: &'d OpenDir,
        content: &[u8],
        mode: u32,
        durability: Option<Durability>,
    ) -> Result<Temp<'d>, StoreError> {
        for _ in 0..Temp::ATTEMPTS {
            let name = temp_name();
            let mut file = match dir.create_new(ctx, &name, mode) {
                Ok(file) => file,
                Err(FsError::Exists) => continue,
                Err(error) => return Err(error.into()),
            };
            let temp = Temp {
                dir,
                name,
                published: false,
            };
            file.write_all(content).map_err(FsError::from)?;
            if let Some(durability) = durability {
                fsroot::sync(ctx, &file, durability)?;
            }
            return Ok(temp);
        }
        Err(FsError::Exists.into())
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn published(mut self) {
        self.published = true;
    }
}

impl Drop for Temp<'_> {
    fn drop(&mut self) {
        if !self.published {
            // Our own file, in a folder we hold locked; a failure leaves a
            // temporary file for `artidir doctor` to list.
            let _ = self.dir.remove_file(&Ctx::background(), &self.name);
        }
    }
}

/// `.artidir-tmp-` and 16 lowercase hex digits, unpredictable and distinct
/// within the process.
fn temp_name() -> String {
    format!(".artidir-tmp-{:016x}", random_u64())
}

/// 64 bits from the standard library's randomly keyed hasher over a counter
/// and the process id: unpredictable, and distinct within the process. For
/// names, not for secrets.
pub(crate) fn random_u64() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(NEXT.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    hasher.finish()
}

/// Folders locked in this process, by (device, inode).
static HELD: Mutex<BTreeSet<(u64, u64)>> = Mutex::new(BTreeSet::new());
static FREED: Condvar = Condvar::new();

#[cfg(test)]
thread_local! {
    /// Whether this thread holds `HELD`.
    static HELD_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The error this thread's next folder lock fails with, as a volume
    /// without locks fails it.
    pub(crate) static LOCK_FAILS: std::cell::Cell<Option<FsError>> = const { std::cell::Cell::new(None) };
}

/// The lock of a folder: this process's claim on its identity, then its
/// `flock`. Dropping it releases the `flock` (the folder closes) and then
/// the claim.
struct DirLock {
    dir: OpenDir,
    _claim: Claim,
}

impl DirLock {
    fn dir(&self) -> &OpenDir {
        &self.dir
    }
}

struct Claim((u64, u64));

impl Drop for Claim {
    fn drop(&mut self) {
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        held.remove(&self.0);
        FREED.notify_all();
    }
}

/// A folder of a store in machine state held locked, against every other
/// writer in this process and in others, until it is dropped.
pub(crate) struct Held(#[allow(dead_code)] DirLock);

/// Locks the folder at `rel`, which must resolve where it is named,
/// waiting as long as `ctx` allows.
pub(crate) fn hold(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<Held, StoreError> {
    let dir = root.open_dir(ctx, rel)?;
    if dir.resolved().rel() != rel {
        return Err(StoreError::Forbidden);
    }
    Ok(Held(lock(ctx, dir)?))
}

/// Locks an open folder, waiting as long as `ctx` allows.
fn lock(ctx: &Ctx, dir: OpenDir) -> Result<DirLock, StoreError> {
    let claim = claim(ctx, dir.identity())?;
    #[cfg(test)]
    if let Some(error) = LOCK_FAILS.take() {
        return Err(error.into());
    }
    let mut pause = Duration::from_millis(1);
    while !dir.try_lock(ctx)? {
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    }
    Ok(DirLock { dir, _claim: claim })
}

/// Claims `key` within the process, waiting as long as `ctx` allows. The
/// context is asked with `HELD` let go: every writer of the process waits
/// on that lock, and a device's question may read the disk.
fn claim(ctx: &Ctx, key: (u64, u64)) -> Result<Claim, StoreError> {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    #[cfg(test)]
    let mut here = Some(crate::testing::Here::mark(&HELD_HERE));
    while held.contains(&key) {
        drop(held);
        #[cfg(test)]
        drop(here.take());
        ctx.check()?;
        held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        #[cfg(test)]
        {
            here = Some(crate::testing::Here::mark(&HELD_HERE));
        }
        if !held.contains(&key) {
            break;
        }
        held = FREED
            .wait_timeout(held, Duration::from_millis(10))
            .map_or_else(|poisoned| poisoned.into_inner().0, |(held, _)| held);
    }
    held.insert(key);
    Ok(Claim(key))
}

/// What a test runs as each write's change is made ([`at_each_change`]).
#[cfg(test)]
type OnChange = Box<dyn FnMut(&Ref) -> Result<(), FsError>>;

#[cfg(test)]
thread_local! {
    /// What a test runs on this thread as each write's change is made.
    static ON_CHANGE: std::cell::RefCell<Option<OnChange>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `f` with `hook` called on this thread at the moment each write's
/// change is made — right after its rename or unlink, before its folder is
/// flushed, history records it, and its caller is answered — with the
/// resolved Ref it changed. An error from `hook` fails the write there, as
/// a failed flush of its folder does.
#[cfg(test)]
pub(crate) fn at_each_change<T>(
    hook: impl FnMut(&Ref) -> Result<(), FsError> + 'static,
    f: impl FnOnce() -> T,
) -> T {
    ON_CHANGE.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    let out = f();
    ON_CHANGE.with(|h| *h.borrow_mut() = None);
    out
}

/// Calls the hook of [`at_each_change`], if this thread has one.
#[cfg(test)]
fn changed(target: &Ref) -> Result<(), StoreError> {
    ON_CHANGE.with(|hook| match hook.borrow_mut().as_mut() {
        Some(hook) => hook(target).map_err(StoreError::Fs),
        None => Ok(()),
    })
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod stress;
#[cfg(test)]
mod tests;
