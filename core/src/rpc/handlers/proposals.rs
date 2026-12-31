//! `proposals.list`, `proposals.read`, `proposals.accept`, and
//! `proposals.reject` (`spec/api.md` §3, `spec/refs-and-storage.md` §10,
//! decision 50): what named agents propose, as a window and a device see
//! it, and the user's answer. An accept is the caller's own write, one
//! file at a time, checked again under the caller's capability and the
//! rules of the agent's door; there is no transaction (ARCHITECTURE.md
//! I5), and the result says what became of each proposal.

use super::propose::{store_of, unkept};
use super::{
    Entry, Result, check, check_create, create_error, data_folder_of, echo, encode, guard_as,
    keeper, makes_file, open_source, store_error, walked_error, within_data_files, writes_file,
    wrote,
};
use crate::catalog::Named;
use crate::fsroot::FsError;
use crate::limits::{self, as_usize};
use crate::policy::{self, Makes, Op, PrincipalKind};
use crate::proposals::{Kept, Kind, Proposal, Proposals, Unread};
use crate::refs::Ref;
use crate::rpc::api::{
    AcceptState, ErrorReason, JsonObject, ProposalOp, ProposalState, ProposalsAcceptParams,
    ProposalsAcceptResult, ProposalsAcceptResultProposal,
    ProposalsAcceptResultProposalDetail as StaleDetail, ProposalsListParams, ProposalsListResult,
    ProposalsListResultProposal, ProposalsListResultUnreadableItem, ProposalsReadParams,
    ProposalsReadResult, ProposalsRejectParams, ProposalsRejectResult,
};
use crate::rpc::codec::rfc3339;
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use crate::rpc::principals::level_reaches;
use crate::store::{self, Guards, Rejection, Revision, StoreError};
use serde_json::value::RawValue;
use std::path::Path;
use std::time::SystemTime;

/// `proposals.list`: the proposals of every agent, or of one, for files
/// the caller may read, under the folder each source is now, at or under
/// `app`, newest first, to `ListPageMax`; each with its state, read from
/// the file on disk.
pub(super) fn proposals_list(call: &Call<'_>) -> Result<Box<RawValue>> {
    let p: ProposalsListParams = call.params()?;
    let app = p.app.as_deref().map(|t| call.parse_ref(t)).transpose()?;
    let store = store_of(call)?;
    // What age dropped is swept here too, for every agent, so an agent
    // that proposes no more leaves nothing behind.
    store.prune_every(call.ctx, call.dispatcher.now());
    let kept = scan(call, store, p.agent.as_deref())?;
    let mut shown: Vec<&Proposal> = kept
        .proposals
        .iter()
        .filter(|proposal| visible(call, proposal))
        .filter(|proposal| {
            app.as_ref()
                .is_none_or(|app| at_or_under(&proposal.target, app))
        })
        .collect();
    shown.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.id.cmp(&b.id)));
    // A record that cannot be read names no file, so only the shell, which
    // may read every file, is shown it, and only where no app narrows the
    // list; to anyone else it is among what more waits.
    let unread: Vec<&Unread> = if sees_unread(call) && app.is_none() {
        kept.unread.iter().collect()
    } else {
        Vec::new()
    };
    let unlisted = kept.unreadable > u64::try_from(unread.len()).unwrap_or(u64::MAX);
    let truncated =
        shown.len() > as_usize::LIST_PAGE_MAX || unread.len() > as_usize::LIST_PAGE_MAX || unlisted;
    shown.truncate(as_usize::LIST_PAGE_MAX);
    let unreadable: Vec<ProposalsListResultUnreadableItem> = unread
        .into_iter()
        .take(as_usize::LIST_PAGE_MAX)
        .map(|unread| ProposalsListResultUnreadableItem {
            agent: unread.agent.clone(),
            id: unread.id.clone(),
        })
        .collect();
    let mut proposals = Vec::with_capacity(shown.len());
    for proposal in shown {
        call.ctx.check().map_err(RpcError::stopped)?;
        proposals.push(ProposalsListResultProposal {
            agent: proposal.agent.clone(),
            app: app_of(call, proposal),
            at: rfc3339(proposal.at),
            base: proposal.base.as_ref().map(Revision::to_string),
            id: proposal.id.clone(),
            op: op_of(proposal.op),
            r#ref: proposal.target.to_string(),
            revision: proposal.revision.as_ref().map(Revision::to_string),
            run: proposal.run.clone(),
            size: (proposal.op != Kind::Delete).then_some(proposal.size),
            state: state_of(call, proposal)?,
        });
    }
    reply(&ProposalsListResult {
        proposals,
        truncated,
        unreadable: (!unreadable.is_empty()).then_some(unreadable),
    })
}

/// `proposals.read`: the bytes a proposal would write, as `file.read`
/// gives a file; none for a delete. One the caller may not read is not
/// there for it.
pub(super) fn proposals_read(call: &Call<'_>) -> Result<Box<RawValue>> {
    let p: ProposalsReadParams = call.params()?;
    let store = store_of(call)?;
    let kept = scan(call, store, None)?;
    let proposal = match lookup(call, &kept, &p.id) {
        Looked::Found(proposal) => proposal,
        Looked::Gone => return Err(RpcError::no_proposal()),
        Looked::Unknowable | Looked::Unread(_) => return Err(unknowable(call, &p.id)),
    };
    let bytes = match store.bytes(call.ctx, proposal) {
        Ok(bytes) => bytes,
        // Replaced or settled since the scan, its bytes went with it: no
        // proposal of that id is there. One still there is damaged, and
        // one not found while a record cannot be read is never taken for
        // none.
        Err(error) => {
            let again = scan(call, store, None)?;
            return Err(match lookup(call, &again, &p.id) {
                Looked::Gone => RpcError::no_proposal(),
                Looked::Unknowable | Looked::Unread(_) => unknowable(call, &p.id),
                Looked::Found(_) => unkept(call, error, &proposal.target, Op::Read),
            });
        }
    };
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let (encoding, content) = encode(bytes, p.encoding);
    reply(&ProposalsReadResult {
        app: app_of(call, proposal),
        content,
        encoding,
        id: proposal.id.clone(),
        r#ref: proposal.target.to_string(),
        size,
    })
}

/// `proposals.accept`: each proposal, in the order asked, written as the
/// caller's own write and then dropped. A proposal whose file is no
/// longer at its base is `stale`, one the write refuses is `refused`, and
/// both stay; one not there for the caller is `gone`. Once the request is
/// stopped, each proposal not yet written is `refused` with the stop, and
/// those written are still named.
pub(super) fn proposals_accept(call: &Call<'_>) -> Result<Box<RawValue>> {
    let p: ProposalsAcceptParams = call.params()?;
    let store = store_of(call)?;
    let kept = scan(call, store, None)?;
    let mut proposals = Vec::with_capacity(p.ids.len());
    for id in p.ids {
        let answer = if let Err(stop) = call.ctx.check() {
            refused(&RpcError::stopped(stop))
        } else {
            match lookup(call, &kept, &id) {
                Looked::Found(proposal) => accept(call, store, proposal),
                Looked::Gone => Answer::only(AcceptState::Gone),
                Looked::Unknowable | Looked::Unread(_) => refused(&unknowable(call, &id)),
            }
        };
        proposals.push(ProposalsAcceptResultProposal {
            detail: answer.detail,
            error: answer.error,
            id,
            revision: answer.revision.as_ref().map(Revision::to_string),
            state: answer.state,
        });
    }
    reply(&ProposalsAcceptResult { proposals })
}

/// `proposals.reject`: each proposal dropped, every one checked first: the
/// caller drops only proposals for files it may write, and one not there
/// for it is no failure. Nothing is dropped when any is refused.
pub(super) fn proposals_reject(call: &Call<'_>) -> Result<Box<RawValue>> {
    let p: ProposalsRejectParams = call.params()?;
    let store = store_of(call)?;
    let kept = scan(call, store, None)?;
    let mut dropped = Vec::new();
    let mut unread = Vec::new();
    for id in &p.ids {
        match lookup(call, &kept, id) {
            Looked::Found(proposal) => {
                check(call, Op::Write, &proposal.target)?;
                dropped.push(proposal);
            }
            Looked::Unread(record) => unread.push(record),
            Looked::Gone => {}
            Looked::Unknowable => return Err(unknowable(call, id)),
        }
    }
    let now = call.dispatcher.now();
    for record in unread {
        call.ctx.check().map_err(RpcError::stopped)?;
        let lock = store
            .lock(call.ctx, &record.agent)
            .and_then(|lock| lock.remove_unread(call.ctx, record).map(|_| ()));
        lock.map_err(|e| call.internal(&format!("proposals: {}: {e:?}", record.id)))?;
    }
    for proposal in dropped {
        call.ctx.check().map_err(RpcError::stopped)?;
        let lock = store
            .lock(call.ctx, &proposal.agent)
            .map_err(|e| unkept(call, e, &proposal.target, Op::Write))?;
        if let Some(current) = current_version(call, store, proposal, now)? {
            lock.remove(call.ctx, &current)
                .map_err(|e| unkept(call, e, &proposal.target, Op::Write))?;
        }
    }
    reply(&ProposalsRejectResult {})
}

/// What became of one proposal asked to be accepted.
struct Answer {
    state: AcceptState,
    revision: Option<Revision>,
    detail: Option<StaleDetail>,
    error: Option<JsonObject>,
}

impl Answer {
    fn only(state: AcceptState) -> Answer {
        Answer {
            state,
            revision: None,
            detail: None,
            error: None,
        }
    }

    fn stale(detail: StaleDetail) -> Answer {
        Answer {
            detail: Some(detail),
            ..Answer::only(AcceptState::Stale)
        }
    }
}

/// One proposal accepted, under the store's lock, if it is still the
/// version the caller named.
fn accept(call: &Call<'_>, store: &Proposals, proposal: &Proposal) -> Answer {
    let answer = accept_unless_stopped(call, store, proposal);
    // A refusal the stop caused is the stop's.
    match (answer.state, call.ctx.check()) {
        (AcceptState::Refused, Err(stop)) => refused(&RpcError::stopped(stop)),
        _ => answer,
    }
}

fn accept_unless_stopped(call: &Call<'_>, store: &Proposals, proposal: &Proposal) -> Answer {
    let target = &proposal.target;
    let op = proposal.op.op();
    let lock = match store.lock(call.ctx, &proposal.agent) {
        Ok(lock) => lock,
        Err(e) => return refused(&unkept(call, e, target, op)),
    };
    let now = call.dispatcher.now();
    let current = match current_version(call, store, proposal, now) {
        Ok(Some(current)) => current,
        Ok(None) => return Answer::only(AcceptState::Gone),
        Err(error) => return refused(&error),
    };
    // Judged again as a proposal of the level it was made under, for the
    // app it names, would be judged now, never by the set as it is
    // (decision 50).
    let reached = open_source(call, target).and_then(|(root, _)| {
        level_reaches(call.ctx, root, &current.made, op, target)
            .map_err(|e| store_error(call, StoreError::Fs(e), target, op, None))
    });
    match reached {
        Ok(true) => {}
        Ok(false) => return Answer::stale(StaleDetail::Level),
        Err(error) => return refused(&error),
    }
    let bytes = match store.bytes(call.ctx, &current) {
        Ok(bytes) => bytes,
        Err(e) => return refused(&unkept(call, e, target, op)),
    };
    // The agent and the run come from the proposal's record alone.
    let ctx = call.ctx.accepting(&current.agent, current.run.as_deref());
    let accepting = Call { ctx: &ctx, ..*call };
    let written = match current.op {
        Kind::Replace => current
            .base
            .as_ref()
            .ok_or_else(|| call.internal("proposals: a replace without a base"))
            .and_then(|base| replace_exactly(&accepting, &current, &bytes, base))
            .map(Some),
        Kind::Create => create_exactly(&accepting, &current, &bytes).map(Some),
        Kind::Delete => current
            .base
            .as_ref()
            .ok_or_else(|| call.internal("proposals: a delete without a base"))
            .and_then(|base| delete_exactly(&accepting, &current, base))
            .map(|()| None),
    };
    match written {
        Ok(revision) => {
            // The write is durable: drop the proposal even if the request
            // has run out since, and call it accepted whatever the drop
            // meets, since the file holds it.
            let _ = lock.remove(&ctx.finishing(), &current);
            Answer {
                revision,
                ..Answer::only(AcceptState::Accepted)
            }
        }
        Err(error) => match error.reason {
            ErrorReason::Conflict | ErrorReason::Exists | ErrorReason::NotFound => {
                Answer::stale(StaleDetail::Changed)
            }
            _ => refused(&error),
        },
    }
}

/// The version of `proposal` the store holds now, if it is still the one
/// named: the agent may have replaced it since the scan, or the user
/// answered it in another window.
fn current_version(
    call: &Call<'_>,
    store: &Proposals,
    proposal: &Proposal,
    now: SystemTime,
) -> Result<Option<Proposal>> {
    let found = store
        .find(
            call.ctx,
            &proposal.agent,
            Path::new(&proposal.root),
            &proposal.target,
            now,
        )
        .map_err(|e| unkept(call, e, &proposal.target, Op::Read))?;
    Ok(found.filter(|found| found.id == proposal.id))
}

/// `bytes` in place of the file at `base`, as `file.write` writes, landing
/// only at the Ref the proposal names.
fn replace_exactly(
    call: &Call<'_>,
    proposal: &Proposal,
    bytes: &[u8],
    base: &Revision,
) -> Result<Revision> {
    let target = &proposal.target;
    check(call, Op::Write, target)?;
    let (root, path) = open_source(call, target)?;
    let keeper = keeper(call, path);
    let door = guard_as(call, root, Some(bytes), proposal.principal);
    let checked = |resolved: &Ref| {
        only_at(target, resolved)?;
        door(resolved)
    };
    let named = Entry::new(Ok(Named::No));
    let guards = Guards {
        allow: &writes_file(call, root, &named, Op::Write),
        check: &checked,
        keeper: keeper.as_ref(),
        echo: &echo(call, root),
    };
    let written = store::replace_checked(call.ctx, root, target.rel(), bytes, base, guards)
        .map_err(|e| walked_error(call, e, &named, target, Op::Write, None))?;
    wrote(call, &written.resolved);
    Ok(written.revision)
}

/// The file made with `bytes`, never over one, as `file.create` makes it:
/// the folders it makes in an app's `data/` each an ancestor of the Ref,
/// and the file landing only at the Ref the proposal names.
fn create_exactly(call: &Call<'_>, proposal: &Proposal, bytes: &[u8]) -> Result<Revision> {
    let target = &proposal.target;
    check_create(call, target)?;
    let (root, path) = open_source(call, target)?;
    let keeper = keeper(call, path);
    let data = data_folder_of(call, root, target, Op::Create)?;
    if let Some(data) = &data {
        within_data_files(call, root, data, target, Op::Create)?;
    }
    // The file is opened as `file.create` opens it, its walk included:
    // an accept makes no file its accepter could not make.
    let named = Entry::new(Ok(Named::No));
    let makes_file = makes_file(call, root, &named);
    let makes_folder = |r: &Ref| {
        r.source() == target.source()
            && r != target
            && target.rel().is_within(r.rel())
            && policy::check_create(call.capability, r, Makes::Folders).is_ok()
    };
    let folders = store::Folders {
        data: data.as_ref(),
        allow: &makes_folder,
    };
    let door = guard_as(call, root, Some(bytes), proposal.principal);
    let checked = |resolved: &Ref| {
        only_at(target, resolved)?;
        door(resolved)
    };
    let guards = Guards {
        allow: &makes_file,
        check: &checked,
        keeper: keeper.as_ref(),
        echo: &echo(call, root),
    };
    let written = store::create_checked(call.ctx, root, target.rel(), bytes, folders, guards)
        .map_err(|e| create_error(call, e, &named, target, Op::Create))?;
    wrote(call, &written.resolved);
    Ok(written.revision)
}

/// The file deleted at `base`, as `file.delete` deletes, only at the Ref
/// the proposal names; its bytes stay in history.
fn delete_exactly(call: &Call<'_>, proposal: &Proposal, base: &Revision) -> Result<()> {
    let target = &proposal.target;
    check(call, Op::Delete, target)?;
    let (root, path) = open_source(call, target)?;
    let keeper = keeper(call, path);
    let door = guard_as(call, root, None, proposal.principal);
    let checked = |resolved: &Ref| {
        only_at(target, resolved)?;
        door(resolved)
    };
    let named = Entry::new(Ok(Named::No));
    let guards = Guards {
        allow: &writes_file(call, root, &named, Op::Delete),
        check: &checked,
        keeper: keeper.as_ref(),
        echo: &echo(call, root),
    };
    let resolved = store::delete_checked(call.ctx, root, target.rel(), base, guards)
        .map_err(|e| walked_error(call, e, &named, target, Op::Delete, None))?;
    wrote(call, &resolved);
    Ok(())
}

/// A write that lands only at `target`: a Ref that resolves elsewhere now
/// is refused as a link that leaves the source is.
fn only_at(target: &Ref, resolved: &Ref) -> std::result::Result<(), Rejection> {
    if resolved == target {
        Ok(())
    } else {
        Err(Rejection::Fs(FsError::Forbidden))
    }
}

/// Whether the file on disk is still at `proposal`'s base: for a create,
/// whether there is still no file. A file that resolves elsewhere now, or
/// is past `ReadMaxBytes`, is not; a file that cannot be read is an error,
/// never either answer.
fn state_of(call: &Call<'_>, proposal: &Proposal) -> Result<ProposalState> {
    let target = &proposal.target;
    let (root, _) = open_source(call, target)?;
    let only_here = |resolved: &Ref| resolved == target;
    let current = match store::read(call.ctx, root, target.rel(), limits::READ, &only_here) {
        Ok(read) => Some(read.revision),
        Err(StoreError::Fs(FsError::NotFound)) => None,
        // A file that cannot be read, or what is no file, is not known to
        // be at `base`: stale, and the list stays whole, so a window keeps
        // every id to answer. A stopped request stops.
        Err(_) => {
            call.ctx.check().map_err(RpcError::stopped)?;
            return Ok(ProposalState::Stale);
        }
    };
    Ok(if current == proposal.base {
        ProposalState::Waiting
    } else {
        ProposalState::Stale
    })
}

/// Every proposal of every agent, or of `agent`, that age has not
/// dropped.
fn scan(call: &Call<'_>, store: &Proposals, agent: Option<&str>) -> Result<Kept> {
    store
        .every(call.ctx, agent, call.dispatcher.now())
        .map_err(|error| match call.ctx.check() {
            Err(stop) => RpcError::stopped(stop),
            Ok(()) => call.internal(&format!("proposals: the store cannot be read: {error:?}")),
        })
}

/// What the scan holds of an id, for this caller.
enum Looked<'k> {
    Found(&'k Proposal),
    /// A record that cannot be read, which the shell lists by this id.
    Unread(&'k Unread),
    /// Not there, or not there for this caller.
    Gone,
    /// Not among the records read, while some could not be read.
    Unknowable,
}

fn lookup<'k>(call: &Call<'_>, kept: &'k Kept, id: &str) -> Looked<'k> {
    if let Some(proposal) = kept.proposals.iter().find(|proposal| proposal.id == id) {
        return if visible(call, proposal) {
            Looked::Found(proposal)
        } else {
            Looked::Gone
        };
    }
    match kept.unread.iter().find(|unread| unread.id == id) {
        Some(unread) if sees_unread(call) => Looked::Unread(unread),
        _ if kept.unreadable > 0 => Looked::Unknowable,
        _ => Looked::Gone,
    }
}

/// Whether the caller is shown records that cannot be read: the shell,
/// which may read every file, since such a record names none it can tell.
fn sees_unread(call: &Call<'_>) -> bool {
    call.principal.kind == PrincipalKind::Shell
}

/// Whether the caller sees `proposal`: made under the folder its source is
/// now, and for a file the caller may read.
fn visible(call: &Call<'_>, proposal: &Proposal) -> bool {
    call.source(proposal.target.source())
        .is_some_and(|source| source.root.is_some() && proposal.under(&source.path))
        && policy::check(call.capability, Op::Read, &proposal.target).is_ok()
}

/// The Ref of the app the grant `proposal` was made under was minted for,
/// so a window shows which app it is for; none where it names none, or
/// where the caller may not list that folder.
fn app_of(call: &Call<'_>, proposal: &Proposal) -> Option<String> {
    let app = Ref::new(
        proposal.target.source().clone(),
        proposal.made.app()?.clone(),
    );
    policy::check(call.capability, Op::List, &app)
        .is_ok()
        .then(|| app.to_string())
}

fn at_or_under(target: &Ref, folder: &Ref) -> bool {
    target.source() == folder.source() && target.rel().is_within(folder.rel())
}

fn op_of(kind: Kind) -> ProposalOp {
    match kind {
        Kind::Replace => ProposalOp::Write,
        Kind::Create => ProposalOp::Create,
        Kind::Delete => ProposalOp::Delete,
    }
}

/// `internal`, logged: an id not among the records read, while some could
/// not be read, is never taken for one that is not there.
fn unknowable(call: &Call<'_>, id: &str) -> RpcError {
    call.internal(&format!(
        "proposals: {id} is not among the records read, and some cannot be read"
    ))
}

/// `refused`, with `error`'s data.
fn refused(error: &RpcError) -> Answer {
    let data = error
        .data_text()
        .and_then(|text| serde_json::from_str(text.get()).ok())
        .unwrap_or_else(|| {
            let mut data = JsonObject::new();
            data.insert("reason".into(), "internal".into());
            data
        });
    Answer {
        error: Some(data),
        ..Answer::only(AcceptState::Refused)
    }
}
