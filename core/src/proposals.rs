//! `core/proposals`: what named agents propose and the user has not yet
//! accepted or rejected (`spec/refs-and-storage.md` §10, decision 50).
//! Machine state, never content authority, never synced; losing it loses
//! what waited.
//!
//! Layout: `proposals/<agent>/<key>.json`, one record for each file an
//! agent proposes to change, where the key digests the source root and the
//! Ref, so a proposal never follows a Ref into another workspace; and
//! `proposals/<agent>/<id>.bytes`, what it would write, for a replace or a
//! create. An id is `p-` and 16 lowercase hex digits, new for each version
//! of a proposal. Every name in the store is an agent's name, a digest, or
//! an id, each checked against its grammar before it reaches a path, and
//! nothing in it is followed through a link.
//!
//! A writer holds the store locked: it writes the new bytes under
//! a new id, replaces the record, and then removes the old bytes. A reader
//! takes the record and then the bytes it names, and checks them against
//! the record's revision.

use crate::clock::{from_unix_ms, unix_ms};
use crate::ctx::Ctx;
use crate::fsroot::{self, EntryKind, FsError, Root};
use crate::limits::{self, as_usize};
use crate::policy::{Level, PrincipalKind};
use crate::refs::{OwnRoot, Ref, Rel, SourceId};
use crate::store::{self, Held, NoHistory, Revision, StoreError, random_u64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// The folder in machine state.
pub(crate) const FOLDER: &str = "proposals";

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// What a proposal would do to its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Replace,
    Create,
    Delete,
}

impl Kind {
    /// The op that makes what the proposal stands for.
    pub(crate) fn op(self) -> crate::policy::Op {
        match self {
            Kind::Replace => crate::policy::Op::Write,
            Kind::Create => crate::policy::Op::Create,
            Kind::Delete => crate::policy::Op::Delete,
        }
    }
}

/// What a proposal was made as: the grant it was kept under, which an
/// accept judges it by. An app's data or code, for the app whose folder,
/// in the source of the proposal's file, the grant was minted for; or a
/// create-only folder's, whose grant is minted for no app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Made {
    Data(Rel),
    Code(Rel),
    Folder,
}

impl Made {
    /// What `level` and `app` make: none where an app's data or code names
    /// no app, or a create-only folder's names one.
    pub(crate) fn of(level: Level, app: Option<Rel>) -> Option<Made> {
        match (level, app) {
            (Level::Data, Some(app)) => Some(Made::Data(app)),
            (Level::Code, Some(app)) => Some(Made::Code(app)),
            (Level::Folder, None) => Some(Made::Folder),
            _ => None,
        }
    }

    pub(crate) fn level(&self) -> Level {
        match self {
            Made::Data(_) => Level::Data,
            Made::Code(_) => Level::Code,
            Made::Folder => Level::Folder,
        }
    }

    /// The folder of the app the grant was minted for.
    pub(crate) fn app(&self) -> Option<&Rel> {
        match self {
            Made::Data(app) | Made::Code(app) => Some(app),
            Made::Folder => None,
        }
    }
}

/// One proposal, as its record holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub(crate) id: String,
    pub(crate) agent: String,
    pub(crate) target: Ref,
    /// The source root it was made under, machine-local, never sent.
    pub(crate) root: String,
    pub(crate) op: Kind,
    pub(crate) at: SystemTime,
    /// The revision of the file it was made against; none for a create.
    pub(crate) base: Option<Revision>,
    /// The digest of what it would write; none for a delete.
    pub(crate) revision: Option<Revision>,
    pub(crate) run: Option<String>,
    /// The bytes it would write; 0 for a delete.
    pub(crate) size: u64,
    /// The kind of principal that proposed it.
    pub(crate) principal: PrincipalKind,
    /// What the grant it was made under stands for, and the app it was
    /// minted for, which an accept judges it by.
    pub(crate) made: Made,
    /// The revision of its record, which a replace is guarded by.
    record: Option<Revision>,
}

impl Proposal {
    /// Whether it was made under the source root at `root`.
    pub(crate) fn under(&self, root: &Path) -> bool {
        self.root == root.to_string_lossy()
    }
}

/// A record as stored.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    id: String,
    agent: String,
    #[serde(rename = "ref")]
    target: String,
    root: String,
    op: Kind,
    at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run: Option<String>,
    size: u64,
    principal: PrincipalKind,
    level: Level,
    /// The app's Ref; absent for a create-only folder's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app: Option<String>,
}

/// What one agent's folder holds.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    pub(crate) proposals: Vec<Proposal>,
    /// Records that cannot be read: each counts toward the bounds, and
    /// age drops it by the time of its file.
    pub(crate) unreadable: u64,
    /// Of those, each that a window may remove: a file, or a link, in the
    /// agent's own folder.
    pub(crate) unread: Vec<Unread>,
}

/// A record in an agent's folder that cannot be read — a later
/// version's, a damaged one, or a link — known by an id made from its
/// file's name, since it holds none this core can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unread {
    pub(crate) id: String,
    pub(crate) agent: String,
    name: String,
}

impl Unread {
    fn new(agent: &str, name: String) -> Unread {
        let mut hasher = Sha256::new();
        hasher.update(b"unread");
        hasher.update([0]);
        hasher.update(agent.as_bytes());
        hasher.update([0]);
        hasher.update(name.as_bytes());
        let digest = Revision::from_digest(&hasher.finalize());
        Unread {
            id: format!("p-{}", &digest.hex()[..16]),
            agent: agent.to_owned(),
            name,
        }
    }
}

/// Why a proposal could not be read or kept: the store's error, or a
/// record or its bytes that are not what they say (`unavailable`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unkept {
    Store(StoreError),
    Damaged,
}

impl From<StoreError> for Unkept {
    fn from(error: StoreError) -> Unkept {
        Unkept::Store(error)
    }
}

impl From<FsError> for Unkept {
    fn from(error: FsError) -> Unkept {
        Unkept::Store(StoreError::Fs(error))
    }
}

/// Whether `text` is a proposal's id: `p-` and 16 lowercase hex digits.
pub(crate) fn is_id(text: &str) -> bool {
    text.strip_prefix("p-").is_some_and(|hex| {
        hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The store of this machine.
pub(crate) struct Proposals {
    root: Root,
}

/// The store held locked, for a change to one agent's proposals.
pub(crate) struct Lock<'p> {
    agent: String,
    _held: Held,
    store: &'p Proposals,
}

impl Proposals {
    /// Opens the folder at `dir`, creating it. It holds the user's
    /// content, so its folders are its owner's alone, 0700, and its files
    /// 0600, whatever the umask.
    pub(crate) fn open(ctx: &Ctx, dir: &Path) -> Result<Proposals, FsError> {
        fsroot::create_private_dir_all(ctx, dir)?;
        Ok(Proposals {
            root: Root::open(ctx, SourceId::own(OwnRoot::Proposals), dir)?,
        })
    }

    /// Locks the store for a change to `agent`'s proposals, making its
    /// folder. The store's own folder is the one held, since each write
    /// into the agent's folder locks that folder as every write does.
    pub(crate) fn lock(&self, ctx: &Ctx, agent: &str) -> Result<Lock<'_>, Unkept> {
        let folder = folder(agent)?;
        let held = store::hold(ctx, &self.root, &Rel::root())?;
        let top = self.root.open_dir(ctx, &Rel::root())?;
        top.make_private_dir(ctx, folder.as_str())?;
        own_dir(ctx, &self.root, &folder)?;
        Ok(Lock {
            agent: agent.to_owned(),
            _held: held,
            store: self,
        })
    }

    /// Holds the store, as a change does, until the hold is dropped.
    pub(crate) fn hold(&self, ctx: &Ctx) -> Result<Held, Unkept> {
        Ok(store::hold(ctx, &self.root, &Rel::root())?)
    }

    /// Drops every proposal of each of `agents`, under `_held`, so that
    /// none lands before the caller is done: a set new to its name begins
    /// with none, whatever a set of that name left, and a set the user
    /// removes takes its own with it (`spec/refs-and-storage.md` §10). A
    /// name without a folder has nothing to drop; anything its folder
    /// holds that cannot be removed is an error, never left for a set.
    pub(crate) fn clear(&self, ctx: &Ctx, _held: &Held, agents: &[&str]) -> Result<(), Unkept> {
        for agent in agents {
            let folder = folder(agent)?;
            let listed = match entries(ctx, &self.root, &folder) {
                Ok(listed) => listed,
                Err(Unkept::Store(StoreError::Fs(FsError::NotFound))) => continue,
                Err(error) => return Err(error),
            };
            let dir = own_dir(ctx, &self.root, &folder)?;
            for entry in &listed {
                match dir.remove_file(ctx, &entry.name) {
                    Ok(()) | Err(FsError::NotFound) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(())
    }

    /// Drops what age has dropped by `now`, for every agent with a folder
    /// here, as each agent's next proposal does; one that cannot be swept
    /// now is swept at another time.
    pub(crate) fn prune_every(&self, ctx: &Ctx, now: SystemTime) {
        for agent in self.agents(ctx).unwrap_or_default() {
            if let Ok(lock) = self.lock(ctx, &agent) {
                let _ = lock.prune(ctx, now);
            }
        }
    }

    /// `agent`'s proposal for `target` under the source root at `root`, if
    /// it made one that age has not dropped by `now`. A record that cannot
    /// be read is `Damaged`, never none.
    pub(crate) fn find(
        &self,
        ctx: &Ctx,
        agent: &str,
        root: &Path,
        target: &Ref,
        now: SystemTime,
    ) -> Result<Option<Proposal>, Unkept> {
        let rel = folder(agent)?
            .join(&format!("{}.json", key(root, target)))
            .map_err(|_| Unkept::Damaged)?;
        let found = match self.record(ctx, &rel) {
            Ok(found) => found,
            Err(Unkept::Store(StoreError::Fs(FsError::NotFound))) => return Ok(None),
            Err(error) => return Err(error),
        };
        if found.agent != agent || &found.target != target || !found.under(root) {
            return Err(Unkept::Damaged);
        }
        Ok((!aged(&found, now)).then_some(found))
    }

    /// The bytes `proposal` would write, checked against its revision.
    pub(crate) fn bytes(&self, ctx: &Ctx, proposal: &Proposal) -> Result<Vec<u8>, Unkept> {
        let Some(revision) = &proposal.revision else {
            return Ok(Vec::new());
        };
        let rel = folder(&proposal.agent)?
            .join(&format!("{}.bytes", proposal.id))
            .map_err(|_| Unkept::Damaged)?;
        let read = store::read(ctx, &self.root, &rel, limits::WRITE, &|r: &Ref| {
            r.rel() == &rel
        })
        .map_err(|error| match error {
            StoreError::Fs(FsError::NotFound) | StoreError::TooLarge { .. } => Unkept::Damaged,
            error => Unkept::Store(error),
        })?;
        if &read.revision != revision {
            return Err(Unkept::Damaged);
        }
        Ok(read.bytes)
    }

    /// The agents that have a folder here, sorted.
    pub(crate) fn agents(&self, ctx: &Ctx) -> Result<Vec<String>, Unkept> {
        let mut agents: Vec<String> = entries(ctx, &self.root, &Rel::root())?
            .into_iter()
            .filter(|e| e.kind == EntryKind::Folder && !e.symlink)
            .map(|e| e.name)
            .filter(|name| is_agent_name(name))
            .collect();
        agents.sort();
        Ok(agents)
    }

    /// `agent`'s proposals that age has not dropped by `now`, oldest first,
    /// and how many records could not be read. A folder that cannot be
    /// listed is an error, never an empty one.
    pub(crate) fn list(&self, ctx: &Ctx, agent: &str, now: SystemTime) -> Result<Kept, Unkept> {
        let folder = folder(agent)?;
        let listed = match entries(ctx, &self.root, &folder) {
            Ok(listed) => listed,
            Err(Unkept::Store(StoreError::Fs(FsError::NotFound))) => return Ok(Kept::default()),
            // A link, or what is no folder: none of it is read, and it is
            // counted as what cannot be.
            Err(Unkept::Store(StoreError::Forbidden | StoreError::Fs(FsError::NotAFolder))) => {
                return Ok(Kept {
                    proposals: Vec::new(),
                    unreadable: 1,
                    unread: Vec::new(),
                });
            }
            Err(error) => return Err(error),
        };
        let mut held = Kept::default();
        let mut records: Vec<_> = listed
            .into_iter()
            .filter(|e| e.name.ends_with(".json"))
            .collect();
        records.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in records {
            let Ok(rel) = folder.join(&entry.name) else {
                held.unreadable += 1;
                continue;
            };
            // A link is never read, and goes as a file does; a folder is
            // counted and stays.
            if entry.kind != EntryKind::File || entry.symlink {
                held.unreadable += 1;
                if entry.symlink {
                    held.unread.push(Unread::new(agent, entry.name));
                }
                continue;
            }
            match self.record(ctx, &rel) {
                Ok(found) if found.agent == agent => {
                    if !aged(&found, now) {
                        held.proposals.push(found);
                    }
                }
                Ok(_) | Err(Unkept::Damaged) => {
                    held.unreadable += 1;
                    held.unread.push(Unread::new(agent, entry.name));
                }
                Err(Unkept::Store(StoreError::Fs(FsError::NotFound))) => {}
                Err(error) => return Err(error),
            }
        }
        held.proposals
            .sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
        Ok(held)
    }

    /// The proposals of every agent, or of `agent` alone, that age has not
    /// dropped by `now`, and how many records could not be read: one
    /// bounded scan, since a proposal is found by its id.
    pub(crate) fn every(
        &self,
        ctx: &Ctx,
        agent: Option<&str>,
        now: SystemTime,
    ) -> Result<Kept, Unkept> {
        let agents = match agent {
            Some(agent) => vec![agent.to_owned()],
            None => self.agents(ctx)?,
        };
        let mut every = Kept::default();
        for agent in agents {
            let held = self.list(ctx, &agent, now)?;
            every.proposals.extend(held.proposals);
            every.unreadable = every.unreadable.saturating_add(held.unreadable);
            every.unread.extend(held.unread);
        }
        Ok(every)
    }

    /// Reads the record at `rel`, never through a link.
    fn record(&self, ctx: &Ctx, rel: &Rel) -> Result<Proposal, Unkept> {
        let read = store::read(ctx, &self.root, rel, limits::HISTORY_RECORD, &|r: &Ref| {
            r.rel() == rel
        })
        .map_err(|error| match error {
            StoreError::TooLarge { .. } | StoreError::Forbidden => Unkept::Damaged,
            StoreError::Fs(FsError::NotFound) => Unkept::Store(StoreError::Fs(FsError::NotFound)),
            StoreError::Fs(FsError::Forbidden | FsError::IsFolder | FsError::NotRegular) => {
                Unkept::Damaged
            }
            error => Unkept::Store(error),
        })?;
        let stored: Record = serde_json::from_slice(&read.bytes).map_err(|_| Unkept::Damaged)?;
        let revision = |text: &Option<String>| -> Result<Option<Revision>, Unkept> {
            text.as_deref()
                .map(|t| Revision::parse(t).ok_or(Unkept::Damaged))
                .transpose()
        };
        let base = revision(&stored.base)?;
        let written = revision(&stored.revision)?;
        let shape = match stored.op {
            Kind::Replace => base.is_some() && written.is_some(),
            Kind::Create => base.is_none() && written.is_some(),
            Kind::Delete => base.is_some() && written.is_none() && stored.size == 0,
        };
        // A create-only folder proposes only creates, and an app's code is
        // never proposed removed.
        let level = match stored.level {
            Level::Data => true,
            Level::Code => stored.op != Kind::Delete,
            Level::Folder => stored.op == Kind::Create,
        };
        // Only an agent proposes, through the MCP host or the command line,
        // and its record lies in its own folder.
        let door = matches!(stored.principal, PrincipalKind::Mcp | PrincipalKind::Cli);
        let own = rel.parent().is_some_and(|p| p.as_str() == stored.agent);
        if stored.version != 1
            || !is_id(&stored.id)
            || !is_agent_name(&stored.agent)
            || !door
            || !own
            || !shape
            || !level
            || stored
                .run
                .as_deref()
                .is_some_and(|r| crate::history::run_id(r).is_none())
        {
            return Err(Unkept::Damaged);
        }
        let target = Ref::parse(&stored.target).map_err(|_| Unkept::Damaged)?;
        if rel.name() != Some(format!("{}.json", key_text(&stored.root, &target)).as_str()) {
            return Err(Unkept::Damaged);
        }
        // An app's data or code is proposed under a grant minted for that
        // app, whose folder holds the target in its source; a create-only
        // folder's, for none. Every record names it as such: one that does
        // not is damaged.
        let app = match &stored.app {
            None => None,
            Some(text) => {
                let app = Ref::parse(text).map_err(|_| Unkept::Damaged)?;
                let holds = app.source() == target.source()
                    && app.rel() != target.rel()
                    && target.rel().is_within(app.rel());
                if !holds {
                    return Err(Unkept::Damaged);
                }
                Some(app.rel().clone())
            }
        };
        let made = Made::of(stored.level, app).ok_or(Unkept::Damaged)?;
        Ok(Proposal {
            id: stored.id,
            agent: stored.agent,
            target,
            root: stored.root,
            op: stored.op,
            at: from_unix_ms(stored.at),
            base,
            revision: written,
            run: stored.run,
            size: stored.size,
            principal: stored.principal,
            made,
            record: Some(read.revision),
        })
    }
}

impl Lock<'_> {
    /// Drops what age has dropped by `now`, records that cannot be read
    /// once their files are that old, and bytes that no record names.
    pub(crate) fn prune(&self, ctx: &Ctx, now: SystemTime) -> Result<(), Unkept> {
        let store = self.store;
        let folder = folder(&self.agent)?;
        let listed = entries(ctx, &store.root, &folder)?;
        let dir = own_dir(ctx, &store.root, &folder)?;
        let mut named: Vec<String> = Vec::new();
        // A record this core cannot read may be a later one's, naming bytes
        // it cannot know: while one stays, no bytes are swept.
        let mut unread = false;
        for entry in &listed {
            if !entry.name.ends_with(".json") {
                continue;
            }
            let Ok(rel) = folder.join(&entry.name) else {
                continue;
            };
            let old = |time: Option<SystemTime>| {
                time.is_some_and(|t| now.duration_since(t).unwrap_or_default() > max_age())
            };
            match store.record(ctx, &rel) {
                Ok(found) if aged(&found, now) => {
                    let _ = dir.remove_file(ctx, &entry.name);
                }
                Ok(found) => named.push(format!("{}.bytes", found.id)),
                Err(Unkept::Damaged) if old(entry.modified) => {
                    let _ = dir.remove_file(ctx, &entry.name);
                }
                Err(Unkept::Damaged) => unread = true,
                Err(Unkept::Store(StoreError::Fs(FsError::NotFound))) => {}
                Err(error) => return Err(error),
            }
        }
        for entry in &listed {
            if !unread && entry.name.ends_with(".bytes") && !named.contains(&entry.name) {
                let _ = dir.remove_file(ctx, &entry.name);
            }
        }
        Ok(())
    }

    /// Keeps `proposal`, with `bytes` for a replace or a create, in place
    /// of `replacing`, the agent's proposal for the same file, if any. Its
    /// id is made here. Refused with `too_large` past the agent's bounds,
    /// counted without what it replaces.
    pub(crate) fn put(
        &self,
        ctx: &Ctx,
        mut proposal: Proposal,
        bytes: &[u8],
        replacing: Option<&Proposal>,
        now: SystemTime,
    ) -> Result<Proposal, Unkept> {
        let store = self.store;
        let folder = folder(&self.agent)?;
        let held = store.list(ctx, &self.agent, now)?;
        let others: Vec<&Proposal> = held
            .proposals
            .iter()
            .filter(|p| replacing.is_none_or(|r| r.id != p.id))
            .collect();
        let files = u64::try_from(others.len()).unwrap_or(u64::MAX) + held.unreadable + 1;
        if files > limits::PROPOSALS_MAX_FILES {
            return Err(StoreError::TooLarge {
                limit: limits::PROPOSALS_FILES,
                actual: files,
            }
            .into());
        }
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let total = others
            .iter()
            .fold(size, |sum, p| sum.saturating_add(p.size));
        if total > limits::PROPOSALS_MAX_BYTES {
            return Err(StoreError::TooLarge {
                limit: limits::PROPOSALS_BYTES,
                actual: total,
            }
            .into());
        }
        proposal.agent.clone_from(&self.agent);
        proposal.size = if proposal.op == Kind::Delete { 0 } else { size };
        proposal.revision = (proposal.op != Kind::Delete).then(|| Revision::of(bytes));
        for _ in 0..8 {
            proposal.id = format!("p-{:016x}", random_u64());
            if proposal.op == Kind::Delete {
                break;
            }
            let rel = folder
                .join(&format!("{}.bytes", proposal.id))
                .map_err(|_| Unkept::Damaged)?;
            let exact = |r: &Ref| r.rel() == &rel;
            match store::create_private(ctx, &store.root, &rel, bytes, &exact, &NoHistory) {
                Ok(_) => break,
                Err(StoreError::Fs(FsError::Exists)) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        let record = Record {
            version: 1,
            id: proposal.id.clone(),
            agent: proposal.agent.clone(),
            target: proposal.target.to_string(),
            root: proposal.root.clone(),
            op: proposal.op,
            at: unix_ms(proposal.at),
            base: proposal.base.as_ref().map(ToString::to_string),
            revision: proposal.revision.as_ref().map(ToString::to_string),
            run: proposal.run.clone(),
            size: proposal.size,
            principal: proposal.principal,
            level: proposal.made.level(),
            app: proposal
                .made
                .app()
                .map(|app| Ref::new(proposal.target.source().clone(), app.clone()).to_string()),
        };
        let mut text = serde_json::to_vec(&record).map_err(|_| Unkept::Damaged)?;
        text.push(b'\n');
        let rel = folder
            .join(&format!(
                "{}.json",
                key_text(&proposal.root, &proposal.target)
            ))
            .map_err(|_| Unkept::Damaged)?;
        let exact = |r: &Ref| r.rel() == &rel;
        let written = match replacing.and_then(|r| r.record.as_ref()) {
            Some(base) => store::replace(ctx, &store.root, &rel, &text, base, &exact, &NoHistory),
            None => store::create_private(ctx, &store.root, &rel, &text, &exact, &NoHistory),
        };
        let written = match written {
            Ok(written) => written,
            Err(error) => {
                self.remove_bytes(ctx, &proposal);
                return Err(error.into());
            }
        };
        proposal.record = Some(written.revision);
        if let Some(old) = replacing {
            self.remove_bytes(ctx, old);
        }
        Ok(proposal)
    }

    /// Drops `proposal`: its record, then its bytes. One another process
    /// dropped first is no failure.
    pub(crate) fn remove(&self, ctx: &Ctx, proposal: &Proposal) -> Result<(), Unkept> {
        let store = self.store;
        let folder = folder(&self.agent)?;
        let dir = own_dir(ctx, &store.root, &folder)?;
        let name = format!("{}.json", key_text(&proposal.root, &proposal.target));
        match dir.remove_file(ctx, &name) {
            Ok(()) | Err(FsError::NotFound) => {}
            Err(error) => return Err(error.into()),
        }
        self.remove_bytes(ctx, proposal);
        Ok(())
    }

    /// Removes `unread` from this agent's folder while it still cannot be
    /// read: one that can be now, or is gone, is left. Its bytes, which
    /// it names to no one, go at the next prune. Whether it was removed.
    pub(crate) fn remove_unread(&self, ctx: &Ctx, unread: &Unread) -> Result<bool, Unkept> {
        if unread.agent != self.agent {
            return Ok(false);
        }
        let store = self.store;
        let folder = folder(&self.agent)?;
        let rel = folder.join(&unread.name).map_err(|_| Unkept::Damaged)?;
        match store.record(ctx, &rel) {
            Ok(found) if found.agent == self.agent => return Ok(false),
            Err(Unkept::Store(StoreError::Fs(FsError::NotFound))) => return Ok(false),
            Ok(_) | Err(Unkept::Damaged) => {}
            Err(error) => return Err(error),
        }
        let dir = own_dir(ctx, &store.root, &folder)?;
        match dir.remove_file(ctx, &unread.name) {
            Ok(()) => Ok(true),
            Err(FsError::NotFound) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    fn remove_bytes(&self, ctx: &Ctx, proposal: &Proposal) {
        if proposal.op == Kind::Delete || !is_id(&proposal.id) {
            return;
        }
        let Ok(folder) = folder(&self.agent) else {
            return;
        };
        if let Ok(dir) = own_dir(ctx, &self.store.root, &folder) {
            let _ = dir.remove_file(ctx, &format!("{}.bytes", proposal.id));
        }
    }
}

impl Proposal {
    /// A proposal not yet kept: its id and size are made as it is kept.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        target: Ref,
        root: &Path,
        op: Kind,
        at: SystemTime,
        base: Option<Revision>,
        run: Option<String>,
        principal: PrincipalKind,
        made: Made,
    ) -> Proposal {
        Proposal {
            id: String::new(),
            agent: String::new(),
            target,
            root: root.to_string_lossy().into_owned(),
            op,
            at,
            base,
            revision: None,
            run,
            size: 0,
            principal,
            made,
            record: None,
        }
    }
}

/// Whether `text` may name an agent (`spec/mcp.md` §2): the grammar of a
/// run's id, `^[a-z0-9][a-z0-9-]{0,63}$`.
pub(crate) fn is_agent_name(text: &str) -> bool {
    crate::history::run_id(text).is_some()
}

/// The entries of `folder`, all of them: a folder that holds more than a
/// walk may list is not read as a part of itself.
fn entries(ctx: &Ctx, root: &Root, folder: &Rel) -> Result<Vec<fsroot::Listed>, Unkept> {
    own_dir(ctx, root, folder)?;
    let listing = root.list(ctx, folder, as_usize::SCAN_MAX_ENTRIES)?;
    if listing.truncated {
        return Err(Unkept::Damaged);
    }
    Ok(listing.entries)
}

/// The folder at `folder`, opened as itself: one a link stands for, or
/// leads through, is `Forbidden`, never followed.
fn own_dir(ctx: &Ctx, root: &Root, folder: &Rel) -> Result<fsroot::OpenDir, Unkept> {
    let dir = root.open_dir(ctx, folder)?;
    if dir.resolved().rel() != folder {
        return Err(Unkept::Store(StoreError::Forbidden));
    }
    Ok(dir)
}

/// `agent`'s folder, once its name is checked.
fn folder(agent: &str) -> Result<Rel, Unkept> {
    if !is_agent_name(agent) {
        return Err(Unkept::Damaged);
    }
    Rel::parse(agent).map_err(|_| Unkept::Damaged)
}

fn max_age() -> Duration {
    DAY * u32::try_from(limits::PROPOSALS_MAX_AGE_DAYS).unwrap_or(u32::MAX)
}

/// Whether age has dropped `proposal` by `now`.
fn aged(proposal: &Proposal, now: SystemTime) -> bool {
    now.duration_since(proposal.at).unwrap_or_default() > max_age()
}

/// The name of the record for `target` under the source root at `root`.
fn key(root: &Path, target: &Ref) -> String {
    key_text(&root.to_string_lossy(), target)
}

fn key_text(root: &str, target: &Ref) -> String {
    let mut hasher = Sha256::new();
    hasher.update(root.as_bytes());
    hasher.update([0]);
    hasher.update(target.to_string().as_bytes());
    Revision::from_digest(&hasher.finalize()).hex().to_owned()
}

#[cfg(test)]
mod tests;
