//! A named agent's proposal (decision 50): a write it may not make, judged as
//! that write would be and kept in machine state, the file unchanged.
//!
//! Only `file.write`, `file.create`, `file.delete`, and the tools
//! `arti_save`, `arti_delete`, and `arti_update_app` come here, and only
//! once the caller's capability refused the write and holds `propose` for
//! it. Every other write stays strict. A caller that may write is answered
//! as before, at the cost of one more look at its grants in memory.

use super::{
    Entry, Making, create_error, entry_unknown, makes_file_as, store_error, walked_error,
    within_data_files, writes_file_as,
};
use super::{Form, Result, create_as, delete_as, fs_error, guard, open_source, replace_as};
use crate::catalog::Named;
use crate::fsroot::FsError;
use crate::policy::{self, Makes, Op, PrincipalKind};
use crate::proposals::{Kind, Lock, Made, Proposal, Proposals, Unkept};
use crate::refs::{Ref, Rel};
use crate::rpc::dispatch::Call;
use crate::rpc::error::RpcError;
use crate::store::{self, Revision, StoreError};
use std::path::Path;
use std::sync::Arc;

/// What a write by a caller that may propose did.
#[derive(Debug)]
pub(in crate::rpc) enum Outcome {
    /// The file changed, to this revision.
    Written(Revision),
    /// The file is deleted.
    Removed,
    /// The file is unchanged; this proposal waits for the user.
    Proposed(Box<Proposal>),
    /// The caller's own proposal to make the file is withdrawn.
    Withdrawn,
}

impl Outcome {
    /// The revision a result gives: none unless the file changed.
    pub(in crate::rpc) fn revision(&self) -> Option<String> {
        match self {
            Outcome::Written(revision) => Some(revision.to_string()),
            Outcome::Removed | Outcome::Proposed(_) | Outcome::Withdrawn => None,
        }
    }

    /// The proposal's id a result gives: none unless one waits.
    pub(in crate::rpc) fn proposal(&self) -> Option<String> {
        match self {
            Outcome::Proposed(proposal) => Some(proposal.id.clone()),
            Outcome::Written(_) | Outcome::Removed | Outcome::Withdrawn => None,
        }
    }
}

/// What a proposer's write is guarded by: what it reads of its own
/// proposals, for a call that names a Ref, or the disk, for a call in an
/// app's form and for `put` (`spec/refs-and-storage.md` §10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::rpc) enum Guard {
    Overlay,
    Disk,
}

/// Whether the caller is refused `op` on `target` and may propose it
/// instead: decided in memory, so a caller that may write, or proposes
/// nothing, opens and reads nothing more.
pub(in crate::rpc) fn proposes(call: &Call<'_>, op: Op, target: &Ref) -> bool {
    let refused = match op {
        Op::Create => policy::check_create(call.capability, target, Makes::Files).is_err(),
        _ => policy::check(call.capability, op, target).is_err(),
    };
    let made = (op == Op::Create).then_some(Makes::Files);
    refused
        && call.capability.agent.is_some()
        && policy::check_propose(call.capability, op, target, made).is_ok()
}

/// Whether `op`, a write or a delete the caller may not make, may still
/// be one over its own proposed create: it may propose the create there.
/// The proposal's path judges it, as a create when its own proposed
/// create is there, and refuses it as the write it is when none is.
fn over_a_create(call: &Call<'_>, op: Op, target: &Ref) -> bool {
    call.capability.agent.is_some()
        && policy::check(call.capability, op, target).is_err()
        && policy::check_propose(call.capability, Op::Create, target, Some(Makes::Files)).is_ok()
}

/// `replace_as`, or its proposal where the caller may only propose it.
pub(in crate::rpc) fn replace_or_propose(
    call: &Call<'_>,
    target: &Ref,
    content: &[u8],
    form: Form,
    base: &Revision,
    guarded: Guard,
) -> Result<Outcome> {
    if !proposes(call, Op::Write, target) && !over_a_create(call, Op::Write, target) {
        return replace_as(call, target, content, form, base).map(Outcome::Written);
    }
    propose(
        call,
        target,
        Change::Replace {
            content,
            form,
            base,
        },
        guarded,
    )
}

/// `create_as`, or its proposal where the caller may only propose it.
pub(in crate::rpc) fn create_or_propose(
    call: &Call<'_>,
    target: &Ref,
    content: &[u8],
    data: impl FnOnce(&Arc<crate::fsroot::Root>) -> Result<Option<Rel>>,
    guarded: Guard,
) -> Result<Outcome> {
    if !proposes(call, Op::Create, target) {
        return create_as(call, target, content, data).map(Outcome::Written);
    }
    let (root, _) = open_source(call, target)?;
    let data = data(root)?;
    propose(call, target, Change::Create { content, data }, guarded)
}

/// `delete_as`, or its proposal where the caller may only propose it.
pub(in crate::rpc) fn delete_or_propose(
    call: &Call<'_>,
    target: &Ref,
    base: &Revision,
    guarded: Guard,
) -> Result<Outcome> {
    if !proposes(call, Op::Delete, target) && !over_a_create(call, Op::Delete, target) {
        return delete_as(call, target, base).map(|()| Outcome::Removed);
    }
    propose(call, target, Change::Delete { base }, guarded)
}

/// The write a proposal stands for.
enum Change<'a> {
    Replace {
        content: &'a [u8],
        form: Form,
        base: &'a Revision,
    },
    Create {
        content: &'a [u8],
        data: Option<Rel>,
    },
    Delete {
        base: &'a Revision,
    },
}

impl Change<'_> {
    fn op(&self) -> Op {
        match self {
            Change::Replace { .. } => Op::Write,
            Change::Create { .. } => Op::Create,
            Change::Delete { .. } => Op::Delete,
        }
    }

    fn content(&self) -> Option<&[u8]> {
        match self {
            Change::Replace { content, .. } | Change::Create { content, .. } => Some(content),
            Change::Delete { .. } => None,
        }
    }

    fn form(&self) -> Option<Form> {
        match self {
            Change::Replace { form, .. } => Some(*form),
            Change::Create { .. } | Change::Delete { .. } => None,
        }
    }
}

/// The store of proposals, or `unsupported` for a core that keeps no
/// machine state.
pub(in crate::rpc) fn store_of<'d>(call: &Call<'d>) -> Result<&'d Proposals> {
    call.dispatcher
        .proposals
        .as_ref()
        .ok_or_else(|| RpcError::unsupported("this core keeps no machine state for proposals"))
}

/// The error of the proposal store: its store's error about `target`, or
/// `internal` for a record or bytes that are not what they say, which is
/// never read as no proposal.
pub(in crate::rpc) fn unkept(call: &Call<'_>, error: Unkept, target: &Ref, op: Op) -> RpcError {
    match error {
        Unkept::Store(StoreError::TooLarge { limit, actual }) => RpcError::too_large(limit, actual),
        Unkept::Store(StoreError::Fs(error)) => fs_error(call, error, None, op),
        Unkept::Store(error) => call.internal(&format!("proposals: {target}: {error:?}")),
        Unkept::Damaged => call.internal(&format!("proposals: {target}: a record cannot be read")),
    }
}

/// Keeps `change` of `target` as the caller's proposal, judged as the
/// write would be, guarded by its own proposal there when `guarded` says
/// so, else by the disk.
fn propose(call: &Call<'_>, target: &Ref, change: Change<'_>, guarded: Guard) -> Result<Outcome> {
    let Some(agent) = &call.capability.agent else {
        return Err(call.refused(target, change.op()));
    };
    let proposals = store_of(call)?;
    let (root, path) = open_source(call, target)?;
    let op = change.op();
    let lock = proposals
        .lock(call.ctx, &agent.name)
        .map_err(|e| unkept(call, e, target, op))?;
    let now = call.dispatcher.now();
    lock.prune(call.ctx, now)
        .map_err(|e| unkept(call, e, target, op))?;
    let mine = proposals
        .find(call.ctx, &agent.name, path, target, now)
        .map_err(|e| unkept(call, e, target, op))?;
    // A write or a delete its caller may not propose comes this far only
    // as one over its own proposed create, by Ref; any other is refused as
    // the write it is.
    let over_a_create = matches!(guarded, Guard::Overlay)
        && mine.as_ref().is_some_and(|mine| mine.op == Kind::Create);
    if op != Op::Create
        && !over_a_create
        && policy::check_propose(call.capability, op, target, None).is_err()
    {
        return Err(call.refused(target, op));
    }
    let keep = Keep {
        call,
        lock: &lock,
        proposals,
        target,
        path,
        now,
    };
    match (guarded, mine) {
        (Guard::Overlay, Some(mine)) => keep.over_mine(change, mine),
        // Judged against the disk, a proposal is based where its caller
        // read the disk, in place of an earlier one of its there.
        (_, mine) => {
            let base = keep.judged(root, &change)?;
            let kind = match &change {
                Change::Replace { .. } => Kind::Replace,
                Change::Create { .. } => Kind::Create,
                Change::Delete { .. } => Kind::Delete,
            };
            keep.put(kind, base, change.content(), mine.as_ref())
        }
    }
}

struct Keep<'a, 'c> {
    call: &'a Call<'c>,
    lock: &'a Lock<'a>,
    proposals: &'a Proposals,
    target: &'a Ref,
    path: &'a Path,
    now: std::time::SystemTime,
}

impl Keep<'_, '_> {
    /// `change`, judged against the disk as the write would be, by the
    /// caller's capability to propose it: the file where the Ref resolves,
    /// which must be the Ref itself, and its revision there, the base the
    /// proposal keeps; none for a create.
    fn judged(
        &self,
        root: &Arc<crate::fsroot::Root>,
        change: &Change<'_>,
    ) -> Result<Option<Revision>> {
        let call = self.call;
        let target = self.target;
        let op = change.op();
        let content = change.content();
        // A write a grant judged at the write proposes is judged as that
        // write is, by its walk, where the file lies.
        let named = Entry::new(Ok(crate::catalog::Named::No));
        let proposes = writes_file_as(call, root, &named, op, Making::Proposed);
        let creates = makes_file_as(call, root, &named, Making::Proposed);
        let checked = guard(call, root, content);
        let judged = match change {
            Change::Replace { content, .. } => {
                store::judge_replace(call.ctx, root, target.rel(), content, &proposes, &checked)
            }
            Change::Delete { .. } => {
                store::judge_delete(call.ctx, root, target.rel(), &proposes, &checked)
            }
            Change::Create { content, data } => {
                if let Some(data) = data {
                    within_data_files(call, root, data, target, Op::Create)?;
                }
                let folder = |r: &Ref| {
                    policy::check_propose(call.capability, Op::Create, r, Some(Makes::Folders))
                        .is_ok()
                };
                let folders = store::Folders {
                    data: data.as_ref(),
                    allow: &folder,
                };
                store::judge_create(
                    call.ctx,
                    root,
                    target.rel(),
                    content,
                    folders,
                    &creates,
                    &checked,
                )
            }
        }
        .map_err(|e| match change {
            Change::Create { .. } => create_error(call, e, &named, target, op),
            _ => walked_error(call, e, &named, target, op, change.form()),
        })?;
        if &judged.target != target {
            return Err(fs_error(call, FsError::Forbidden, Some(target), op));
        }
        let Some((bytes, current)) = judged.current else {
            return Ok(None);
        };
        let base = match change {
            Change::Replace { base, .. } | Change::Delete { base } => *base,
            Change::Create { .. } => return Ok(None),
        };
        if &current != base {
            let stale = store::stale(current, bytes, change.form().is_some());
            return Err(store_error(call, stale, target, op, change.form()));
        }
        Ok(Some(current))
    }

    /// `change` over the caller's own proposal `mine`, which stands for the
    /// file to it: guarded by `mine`'s revision, judged by what it sends,
    /// and kept with `mine`'s base.
    fn over_mine(&self, change: Change<'_>, mine: Proposal) -> Result<Outcome> {
        let call = self.call;
        let target = self.target;
        let op = change.op();
        let absent = mine.op == Kind::Delete;
        // What is kept is judged as the write it stands for: a write over
        // a proposed create stays a create, a delete of one withdraws it,
        // and a create over a proposed delete becomes a write. So a
        // proposer that may propose the create changes and withdraws it,
        // and the grant is asked before the base is compared.
        let kind = match (&change, mine.op) {
            (Change::Delete { .. }, Kind::Create) => None,
            (Change::Delete { .. }, _) => Some(Kind::Delete),
            (_, Kind::Create) => Some(Kind::Create),
            _ => Some(Kind::Replace),
        };
        let kept = kind.map_or(Op::Create, Kind::op);
        let made = (kept == Op::Create).then_some(Makes::Files);
        policy::check_propose(call.capability, kept, target, made)
            .map_err(|_| call.refused(target, op))?;
        match &change {
            Change::Replace { base, .. } | Change::Delete { base } => {
                if absent {
                    return Err(RpcError::not_found(target));
                }
                if Some(*base) != mine.revision.as_ref() {
                    let bytes = self
                        .proposals
                        .bytes(call.ctx, &mine)
                        .map_err(|e| unkept(call, e, target, op))?;
                    let current = mine
                        .revision
                        .clone()
                        .unwrap_or_else(|| Revision::of(&bytes));
                    let stale = store::stale(current, bytes, change.form().is_some());
                    return Err(store_error(call, stale, target, op, change.form()));
                }
            }
            Change::Create { .. } => {
                if !absent {
                    return Err(RpcError::exists(target));
                }
            }
        }
        let (root, _) = open_source(call, target)?;
        // Withdrawing writes nothing: the grant to propose the create is
        // enough, and no walk is asked.
        let Some(kind) = kind else {
            self.lock
                .remove(call.ctx, &mine)
                .map_err(|e| unkept(call, e, target, op))?;
            return Ok(Outcome::Withdrawn);
        };
        super::entry_refused_as(call, root, target, kind.op(), Making::Proposed)?;
        if let Some(content) = change.content() {
            store::within_write_cap(content).map_err(|e| store_error(call, e, target, op, None))?;
        }
        guard(call, root, change.content())(target)
            .map_err(|e| store_error(call, StoreError::Rejected(e), target, op, None))?;
        self.put(kind, mine.base.clone(), change.content(), Some(&mine))
    }

    /// Keeps the proposal, in place of `mine`.
    fn put(
        &self,
        kind: Kind,
        base: Option<Revision>,
        content: Option<&[u8]>,
        mine: Option<&Proposal>,
    ) -> Result<Outcome> {
        let call = self.call;
        let declares = matches!(call.principal.kind, PrincipalKind::Cli | PrincipalKind::Mcp);
        // As a write's record keeps it: a run outside its grammar is
        // dropped, and the proposal is kept.
        let run = call
            .ctx
            .run()
            .filter(|_| declares)
            .and_then(crate::history::run_id);
        let op = kind.op();
        // Kept with what the grant it is made under stands for, and the app
        // it was minted for, which an accept judges it by.
        let made = (op == Op::Create).then_some(Makes::Files);
        let kept_as = made_under(call, op, self.target, made)?;
        let proposal = Proposal::new(
            self.target.clone(),
            self.path,
            kind,
            self.now,
            base,
            run,
            call.principal.kind,
            kept_as,
        );
        let kept = self
            .lock
            .put(
                call.ctx,
                proposal,
                content.unwrap_or_default(),
                mine,
                self.now,
            )
            .map_err(|e| unkept(call, e, self.target, op))?;
        Ok(Outcome::Proposed(Box::new(kept)))
    }
}

/// The grant a proposal of `op` on `target` is kept under, as its level
/// and the folder of the app it was minted for: of the grants that propose
/// it and whose walk finds nothing now, the one minted for the outermost
/// app, then one minted for none, each in the order minted. The agent holds
/// it, so an accept judged by it alone gives the agent nothing it did not
/// hold (`spec/refs-and-storage.md` §10). A grant whose level and app do
/// not make one, which minting never gives, is passed over.
fn made_under(call: &Call<'_>, op: Op, target: &Ref, made: Option<Makes>) -> Result<Made> {
    let mut grants = policy::proposers(call.capability, op, target, made);
    if grants.is_empty() {
        return Err(call.refused(target, op));
    }
    // A stable sort, so the order minted decides among equals.
    grants.sort_by_key(|grant| {
        grant
            .app
            .as_ref()
            .map_or(usize::MAX, |app| app.segments().count())
    });
    let (root, _) = open_source(call, target)?;
    let mut found = Ok(Named::Entry);
    for grant in grants {
        let Some(kept) = grant
            .level
            .and_then(|level| Made::of(level, grant.app.clone()))
        else {
            continue;
        };
        let walks = policy::grant_walks(grant, target);
        match crate::catalog::walks_find(call.ctx, root, target, &walks) {
            Ok(Named::No) => return Ok(kept),
            Err(stop) => found = Err(stop),
            Ok(Named::Unknown) if found.is_ok() => found = Ok(Named::Unknown),
            Ok(_) => {}
        }
    }
    match found {
        Ok(Named::Unknown) => Err(entry_unknown(call, target, op)),
        Err(stop) => Err(RpcError::stopped(stop)),
        Ok(_) => Err(call.refused(target, op)),
    }
}

/// What a proposer reads of its own proposal for a file.
pub(in crate::rpc) struct Mine {
    pub(in crate::rpc) proposal: Proposal,
    /// What the proposal would write.
    pub(in crate::rpc) bytes: Vec<u8>,
    /// Whether the file on disk is no longer as the proposal found it: at
    /// another revision than its base, gone, or, for a create, made.
    pub(in crate::rpc) stale: bool,
}

/// Whether the caller is a named agent that may propose some change of
/// `target`, decided in memory: only such a caller reads its proposals
/// over the disk, and anyone else opens nothing more.
fn may_propose_at(call: &Call<'_>, target: &Ref) -> bool {
    call.capability.agent.is_some()
        && call
            .capability
            .grants
            .iter()
            .any(|g| g.ops.contains(Op::Propose))
        && [Op::Write, Op::Create, Op::Delete]
            .into_iter()
            .any(|op| proposes(call, op, target))
}

/// The caller's own proposal for `target`, when it is a named agent that
/// may propose there and made one that still waits: what it would write,
/// and whether the disk has moved since. A proposed delete reads as no
/// file, `not_found` with the proposal's id. Every other caller is
/// answered none, without a look at the store.
pub(in crate::rpc) fn read_mine(call: &Call<'_>, target: &Ref) -> Result<Option<Mine>> {
    if !may_propose_at(call, target) {
        return Ok(None);
    }
    let Some(agent) = &call.capability.agent else {
        return Ok(None);
    };
    let proposals = store_of(call)?;
    let (root, path) = open_source(call, target)?;
    let now = call.dispatcher.now();
    // Under the store's hold, as a change is made: a replace by the same
    // agent never swaps the record and its bytes between the two reads.
    // The disk is read after it.
    let held = proposals
        .hold(call.ctx)
        .map_err(|e| unkept(call, e, target, Op::Read))?;
    // A record, or bytes, that cannot be read are passed over, and the
    // disk shows: a later version's record fails no read of its agent's.
    let proposal = match proposals.find(call.ctx, &agent.name, path, target, now) {
        Ok(Some(proposal)) => proposal,
        Ok(None) | Err(Unkept::Damaged) => return Ok(None),
        Err(error) => return Err(unkept(call, error, target, Op::Read)),
    };
    if proposal.op == Kind::Delete {
        return Err(RpcError::not_found(target).with_proposal(&proposal.id));
    }
    let bytes = match proposals.bytes(call.ctx, &proposal) {
        Ok(bytes) => bytes,
        Err(Unkept::Damaged) => return Ok(None),
        Err(error) => return Err(unkept(call, error, target, Op::Read)),
    };
    drop(held);
    let allow = super::allow(call, Op::Read);
    let disk = match store::read(call.ctx, root, target.rel(), crate::limits::READ, &allow) {
        Ok(read) => Some(read.revision),
        Err(StoreError::Fs(FsError::NotFound)) => None,
        Err(error) => return Err(store_error(call, error, target, Op::Read, None)),
    };
    let stale = disk != proposal.base;
    Ok(Some(Mine {
        proposal,
        bytes,
        stale,
    }))
}

/// What the caller's own proposals change of the listing of a folder: the
/// entries they add — files proposed made, and folders a proposed create
/// would make on its way — and the files they hide, proposed deleted.
#[derive(Debug, Default)]
pub(in crate::rpc) struct Overlay {
    /// The names added, none of them on the disk.
    pub(in crate::rpc) made: std::collections::BTreeSet<String>,
}

/// `listing`, the entries of the folder `folder` resolves to, as the
/// caller reads them over its own proposals when it is a named agent that
/// proposes (decision 50): a file proposed deleted left out, one proposed
/// changed with its proposal's size and time, one proposed made added,
/// and each folder a proposed create would make on its way added. Anyone
/// else is answered none, without a look at the store.
pub(in crate::rpc) fn overlay_listing(
    call: &Call<'_>,
    folder: &Ref,
    listing: &mut crate::fsroot::Listing,
) -> Result<Option<Overlay>> {
    let cap = call.capability;
    let Some(agent) = &cap.agent else {
        return Ok(None);
    };
    // Only a folder at or above, or below, a place it proposes in can
    // hold a proposal of its.
    let near = |g: &crate::policy::Grant| {
        g.ops.contains(Op::Propose)
            && g.source == *folder.source()
            && (folder.rel().is_within(&g.root) || g.root.is_within(folder.rel()))
    };
    if !cap.grants.iter().any(near) {
        return Ok(None);
    }
    let proposals = store_of(call)?;
    let (_, path) = open_source(call, folder)?;
    // A record that cannot be read is passed over, and the disk shows.
    let held = proposals
        .list(call.ctx, &agent.name, call.dispatcher.now())
        .map_err(|e| unkept(call, e, folder, Op::List))?;
    let mut overlay = Overlay::default();
    let entries = &mut listing.entries;
    for proposal in held.proposals {
        let target = &proposal.target;
        if !proposal.under(path)
            || target.source() != folder.source()
            || !target.rel().is_within(folder.rel())
            || target.rel() == folder.rel()
            || !may_propose_at(call, target)
        {
            continue;
        }
        let Some(below) = target.rel().below(folder.rel()) else {
            continue;
        };
        let mut segments = below.segments();
        let (Some(first), more) = (segments.next(), segments.next().is_some()) else {
            continue;
        };
        let at = entries.iter().position(|e| e.name == first);
        if more {
            // A create below a folder the disk does not hold makes it.
            if at.is_none() && proposal.op == Kind::Create {
                entries.push(crate::fsroot::Listed {
                    name: first.to_owned(),
                    kind: crate::fsroot::EntryKind::Folder,
                    symlink: false,
                    size: 0,
                    modified: Some(proposal.at),
                });
                overlay.made.insert(first.to_owned());
            }
            continue;
        }
        match (proposal.op, at) {
            (Kind::Delete, Some(at)) => {
                entries.remove(at);
            }
            (Kind::Delete, None) => {}
            (_, Some(at)) => {
                if let Some(entry) = entries.get_mut(at)
                    && entry.kind == crate::fsroot::EntryKind::File
                    && !entry.symlink
                {
                    entry.size = proposal.size;
                    entry.modified = Some(proposal.at);
                }
            }
            (_, None) => {
                entries.push(crate::fsroot::Listed {
                    name: first.to_owned(),
                    kind: crate::fsroot::EntryKind::File,
                    symlink: false,
                    size: proposal.size,
                    modified: Some(proposal.at),
                });
                overlay.made.insert(first.to_owned());
            }
        }
    }
    entries.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    Ok(Some(overlay))
}
