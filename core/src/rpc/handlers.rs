//! The handlers, one per method of the table (`spec/api.md` §3). A method
//! without a handler answers `unsupported`; a handler for a name outside the
//! table fails a test.
//!
//! The dispatcher has checked the Refs the params name. Every handler that
//! opens something passes the store an `allow` for the method's op, so the
//! Ref it actually opened is checked too before a byte moves
//! (`spec/capabilities.md` §2).

use super::api::{
    API_VERSION, CoreHelloResult, Encoding, FileCreateParams, FileCreateResult, FileDeleteParams,
    FileDeleteResult, FileReadParams, FileReadResult, FileWriteParams, FileWriteResult,
    Source as SourceInfo, SourceListResult,
};
use super::codec::{base64, from_base64};
use super::dispatch::{Call, Handler, reply};
use super::error::{NOT_DOWNLOADED, RpcError, Why};
use crate::catalog::Named;
use crate::ctx::Stop;
use crate::fsroot::{FsError, Root};
use crate::history::{History, Recording};
use crate::jsontext;
use crate::limits;
use crate::manifest::{self, Manifest, State};
use crate::policy::{self, Makes, Op, PrincipalKind};
use crate::refs::{Ref, Rel, SourceId};
use crate::schema;
use crate::scope::fold;
use crate::store::{self, Guards, Keeper, NoHistory, Rejection, Revision, StoreError};
use crate::watch::Echoing;
use serde_json::value::RawValue;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// The format and bridge versions this core speaks (`spec/api.md` §2), as
/// `core.hello` and `core.contract` give them.
const FORMAT_VERSIONS: [i64; 1] = [2];
const BRIDGE_VERSIONS: [i64; 1] = [2];

type Result<T> = std::result::Result<T, RpcError>;

pub(crate) const HANDLERS: &[(&str, Handler)] = &[
    ("access.get", settings::access_get),
    ("access.set", settings::access_set),
    ("app.create", apps::app_create),
    ("app.entry", guest::app_entry),
    ("app.state", guest::app_state),
    ("artifact.inspect", guest::artifact_inspect),
    ("artifact.reveal", guest::artifact_reveal),
    ("catalog.agents", cards::catalog_agents),
    ("catalog.apps", catalog::catalog_apps),
    ("catalog.list", catalog::catalog_list),
    ("catalog.search", catalog::catalog_search),
    ("catalog.waiting", waiting::catalog_waiting),
    ("consent.grant", guest::consent_grant),
    ("consent.revoke", guest::consent_revoke),
    ("consent.bind", guest::consent_bind),
    ("consent.bindKey", guest::consent_bind_key),
    ("consent.unbindKey", guest::consent_unbind_key),
    ("consent.unbind", guest::consent_unbind),
    ("consent.bindDatabase", guest::consent_bind_database),
    ("consent.unbindDatabase", guest::consent_unbind_database),
    ("consent.catalog", guest::consent_catalog),
    ("core.contract", guest::core_contract),
    ("core.hello", core_hello),
    ("diagnostics.list", diagnostics::diagnostics_list),
    ("diagnostics.report", diagnostics::diagnostics_report),
    ("file.create", file_create),
    ("file.delete", file_delete),
    ("file.read", file_read),
    ("file.write", file_write),
    ("guest.close", guest::guest_close),
    ("guest.folder", guest::guest_folder),
    ("guest.key", guest::guest_key),
    ("guest.open", guest::guest_open),
    ("history.list", history::history_list),
    ("history.read", history::history_read),
    ("history.plan", undo::history_plan),
    ("history.restore", history::history_restore),
    ("history.undo", undo::history_undo),
    ("inbox.send", inbox::inbox_send),
    ("prefs.get", settings::prefs_get),
    ("prefs.set", settings::prefs_set),
    ("proposals.accept", proposals::proposals_accept),
    ("proposals.list", proposals::proposals_list),
    ("proposals.read", proposals::proposals_read),
    ("proposals.reject", proposals::proposals_reject),
    ("source.list", source_list),
    ("source.mount", settings::source_mount),
    ("source.setMain", settings::source_set_main),
    ("source.unmount", settings::source_unmount),
    ("state.get", settings::state_get),
    ("state.set", settings::state_set),
    ("devices.get", settings::devices_get),
    ("devices.add", settings::devices_add),
    ("devices.renew", settings::devices_renew),
    ("devices.set", settings::devices_set),
    ("tool.call", tools::tool_call),
    ("waiting.answer", waiting::waiting_answer),
    ("waiting.prune", waiting::waiting_prune),
    ("watch.subscribe", watch::watch_subscribe),
    ("watch.unsubscribe", watch::watch_unsubscribe),
];

/// `core.hello`: versions and limits, and, for a device, what it holds.
fn core_hello(call: &Call<'_>) -> Result<Box<RawValue>> {
    let device = if call.principal.kind == PrincipalKind::Device {
        call.dispatcher.held_device(call.principal)
    } else {
        None
    };
    reply(&CoreHelloResult {
        api_version: API_VERSION,
        core_version: crate::report::BUILD.version.to_owned(),
        device,
        format_versions: FORMAT_VERSIONS.to_vec(),
        bridge_versions: BRIDGE_VERSIONS.to_vec(),
        limits: limits_by_name(),
    })
}

/// Every limit by its name, as `core.hello` and `core.contract` give them.
fn limits_by_name() -> BTreeMap<String, i64> {
    limits::ALL
        .iter()
        .map(|l| {
            (
                l.name.to_owned(),
                i64::try_from(l.value).unwrap_or(i64::MAX),
            )
        })
        .collect()
}

/// `source.list`: the sources the caller may list, available or not. A
/// source's name is its root folder's name; the path stays in the core.
/// The source one overlaps is named only to a caller this list shows it
/// to.
fn source_list(call: &Call<'_>) -> Result<Box<RawValue>> {
    let listed = |id: &SourceId| {
        call.capability
            .grants
            .iter()
            .any(|g| &g.source == id && g.ops.contains(Op::List))
    };
    let sources = call
        .sources
        .iter()
        .filter(|s| listed(&s.id))
        .map(|s| SourceInfo {
            overlaps: s
                .overlaps
                .as_ref()
                .filter(|other| listed(other))
                .map(SourceId::to_string),
            ..s.info()
        })
        .collect();
    reply(&SourceListResult {
        sources,
        workspace_chosen: call.dispatcher.workspace_chosen(call.ctx),
    })
}

/// `file.read`: the exact bytes and their revision, as UTF-8 text when they
/// are valid UTF-8 and base64 was not asked for, else as base64.
fn file_read(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: FileReadParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    if let Some(mine) = propose::read_mine(call, &target)? {
        let size = u64::try_from(mine.bytes.len()).unwrap_or(u64::MAX);
        let (encoding, content) = encode(mine.bytes, params.encoding);
        let revision = mine.proposal.revision.as_ref().map(ToString::to_string);
        return reply(&FileReadResult {
            content,
            encoding,
            proposal: Some(mine.proposal.id),
            r#ref: params.r#ref,
            revision: revision.unwrap_or_default(),
            size,
            stale: Some(mine.stale),
        });
    }
    let (root, _) = open_source(call, &target)?;
    let read = || {
        store::read(
            call.ctx,
            root,
            target.rel(),
            limits::READ,
            &allow(call, Op::Read),
        )
        .map_err(|e| store_error(call, e, &target, Op::Read, None))
    };
    let read = if params.download == Some(true) {
        downloading(call, root, &target, read)?
    } else {
        read()?
    };
    let size = u64::try_from(read.bytes.len()).unwrap_or(u64::MAX);
    let (encoding, content) = encode(read.bytes, params.encoding);
    reply(&FileReadResult {
        content,
        encoding,
        proposal: None,
        r#ref: params.r#ref,
        revision: read.revision.to_string(),
        size,
        stale: None,
    })
}

/// `read`, the read of the one file at `target` that a person opened, or
/// that the app they are in reads alone: when its content is not on this
/// machine and the host lets the core bring it, the system is asked for it
/// and `read` runs again (`spec/refs-and-storage.md` §3).
fn downloading<T>(
    call: &Call<'_>,
    root: &Root,
    target: &Ref,
    read: impl Fn() -> Result<T>,
) -> Result<T> {
    match read() {
        Err(error)
            if call.dispatcher.downloads && error.detail().as_deref() == Some(NOT_DOWNLOADED) =>
        {
            let may = allow(call, Op::Read);
            store::download(call.ctx, root, target.rel(), limits::READ, &may)
                .map_err(|e| store_error(call, e, target, Op::Read, None))?;
            read()
        }
        answer => answer,
    }
}

/// `file.write`: the digest-guarded replace
/// (`spec/refs-and-storage.md` §5.1).
fn file_write(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: FileWriteParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let content = decode(&params.content, params.encoding)?;
    let base = revision(&params.base_revision, "/baseRevision")?;
    let form = Form::of(params.encoding);
    let done = propose::replace_or_propose(call, &target, &content, form, &base, guarded(call))?;
    reply(&FileWriteResult {
        proposal: done.proposal(),
        r#ref: params.r#ref,
        revision: done.revision(),
    })
}

/// `file.create`: the no-clobber create (`spec/refs-and-storage.md` §5.2).
/// Inside an app's `data/`, the missing folders are made on the way.
fn file_create(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: FileCreateParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let content = decode(&params.content, params.encoding)?;
    let data = |root: &Arc<Root>| data_folder_of(call, root, &target, Op::Create);
    let done = propose::create_or_propose(call, &target, &content, data, guarded(call))?;
    reply(&FileCreateResult {
        proposal: done.proposal(),
        r#ref: params.r#ref,
        revision: done.revision(),
    })
}

/// `file.delete`: the digest-guarded delete (`spec/refs-and-storage.md` §5.5).
fn file_delete(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: FileDeleteParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let base = revision(&params.base_revision, "/baseRevision")?;
    let done = propose::delete_or_propose(call, &target, &base, guarded(call))?;
    reply(&FileDeleteResult {
        proposal: done.proposal(),
    })
}

/// What a write by Ref of a named agent's is guarded by where it may only
/// propose: its own proposal there, as it reads the file; but `put
/// --propose` reads with `get`, the disk, so its write is guarded by the
/// disk (`spec/refs-and-storage.md` §10).
fn guarded(call: &Call<'_>) -> Guard {
    if call.principal.kind == PrincipalKind::Cli {
        Guard::Disk
    } else {
        Guard::Overlay
    }
}

// The three writes every method and tool that changes a file goes through.
// Each checks the caller's capability on the Ref asked for — the dispatcher
// may have already — and has the store check the file it resolves to,
// keeps history, tells the watch before the change, and tells the index
// after it.

/// `content`, which came in `form`, in place of `target`'s bytes at `base`
/// (`spec/refs-and-storage.md` §5.1).
pub(super) fn replace_as(
    call: &Call<'_>,
    target: &Ref,
    content: &[u8],
    form: Form,
    base: &Revision,
) -> Result<Revision> {
    check(call, Op::Write, target)?;
    let (root, path) = open_source(call, target)?;
    let keeper = keeper(call, path);
    let named = Entry::new(Ok(Named::No));
    let guards = Guards {
        allow: &writes_file(call, root, &named, Op::Write),
        check: &guard(call, root, Some(content)),
        keeper: keeper.as_ref(),
        echo: &echo(call, root),
    };
    let written = store::replace_checked(call.ctx, root, target.rel(), content, base, guards)
        .map_err(|e| walked_error(call, e, &named, target, Op::Write, Some(form)))?;
    wrote(call, &written.resolved);
    Ok(written.revision)
}

/// `target` made with `content`, never over a file (§5.2), by a grant
/// that makes files, as asked and as it resolves. `data` names the
/// `data/` folder whose missing folders the create may make, if any.
pub(super) fn create_as(
    call: &Call<'_>,
    target: &Ref,
    content: &[u8],
    data: impl FnOnce(&Arc<Root>) -> Result<Option<Rel>>,
) -> Result<Revision> {
    create_confined(call, target, content, data, None)
}

/// `create_as`, with the file and each folder the create makes kept, as
/// they resolve, below `within`: a link on the way that leads elsewhere is
/// refused as a link that leaves the source is.
pub(super) fn create_within(
    call: &Call<'_>,
    target: &Ref,
    content: &[u8],
    data: impl FnOnce(&Arc<Root>) -> Result<Option<Rel>>,
    within: &Ref,
) -> Result<Revision> {
    create_confined(call, target, content, data, Some(within))
}

fn create_confined(
    call: &Call<'_>,
    target: &Ref,
    content: &[u8],
    data: impl FnOnce(&Arc<Root>) -> Result<Option<Rel>>,
    within: Option<&Ref>,
) -> Result<Revision> {
    check_create(call, target)?;
    let (root, path) = open_source(call, target)?;
    let keeper = keeper(call, path);
    let named = Entry::new(Ok(Named::No));
    let makes_file = makes_file(call, root, &named);
    let makes_folder = |r: &Ref| {
        below(within, r) && policy::check_create(call.capability, r, Makes::Folders).is_ok()
    };
    let data = data(root)?;
    if let Some(data) = &data {
        within_data_files(call, root, data, target, Op::Create)?;
    }
    let folders = store::Folders {
        data: data.as_ref(),
        allow: &makes_folder,
    };
    let guards = Guards {
        allow: &makes_file,
        check: &confined(target, within, guard(call, root, Some(content))),
        keeper: keeper.as_ref(),
        echo: &echo(call, root),
    };
    let written = store::create_checked(call.ctx, root, target.rel(), content, folders, guards)
        .map_err(|e| create_error(call, e, &named, target, Op::Create))?;
    wrote(call, &written.resolved);
    Ok(written.revision)
}

/// `forbidden` for a create a grant that makes no app's entry refused
/// because the walk could not tell `target` from one, naming `op`:
/// `entry_unknown` to a caller that may read `target`, as `read_only` is
/// said, and what the grants say to any other.
pub(super) fn entry_unknown(call: &Call<'_>, target: &Ref, op: Op) -> RpcError {
    if policy::check(call.capability, Op::Read, target).is_ok() {
        RpcError::refused(Why::EntryUnknown, Some(target), Some(op))
    } else {
        call.refused(target, op)
    }
}

/// What the walk of a write found at the file as it resolves, or that it
/// stopped; `No` until it is asked.
pub(super) type Entry = Cell<std::result::Result<Named, Stop>>;

/// A create's store error, naming `op`, as `file.create` says it: one the
/// walk stopped on says that it stopped, and one it refused because it
/// could not tell is `entry_unknown`.
pub(super) fn create_error(
    call: &Call<'_>,
    error: StoreError,
    named: &Entry,
    target: &Ref,
    op: Op,
) -> RpcError {
    walked_error(call, error, named, target, op, None)
}

/// [`create_error`], of a write, a create, or a delete whose content came
/// in `form`, if any.
pub(super) fn walked_error(
    call: &Call<'_>,
    error: StoreError,
    named: &Entry,
    target: &Ref,
    op: Op,
    form: Option<Form>,
) -> RpcError {
    match (error, named.get()) {
        (StoreError::Forbidden, Err(stop)) => RpcError::stopped(stop),
        (StoreError::Forbidden, Ok(Named::Unknown)) => entry_unknown(call, target, op),
        (error, _) => store_error(call, error, target, op, form),
    }
}

/// The refusal the walk gives a write of `op` — a `write`, a `create` of
/// a file, or a `delete` — of `target`, as the write would meet it where
/// the file lies (`spec/capabilities.md` §1), for a judgment made before
/// the write: none where a grant needs no walk or one walk finds nothing;
/// what the caller's grants say where each finds a folder that names it
/// or an app whose code holds it; `entry_unknown` where the walk cannot
/// tell; and the stop where it stopped.
pub(super) fn entry_refused(call: &Call<'_>, root: &Root, target: &Ref, op: Op) -> Result<()> {
    entry_refused_as(call, root, target, op, Making::Own)
}

/// `entry_refused`, of a write made as `making` says.
pub(super) fn entry_refused_as(
    call: &Call<'_>,
    root: &Root,
    target: &Ref,
    op: Op,
    making: Making,
) -> Result<()> {
    let walks = policy::walks(call.capability, op, target, making.proposed());
    match crate::catalog::walks_find(call.ctx, root, target, &walks) {
        Ok(Named::No) => Ok(()),
        Ok(Named::Entry | Named::Code) => Err(call.refused(target, op)),
        Ok(Named::Unknown) => Err(entry_unknown(call, target, op)),
        Err(stop) => Err(RpcError::stopped(stop)),
    }
}

/// `target` deleted at `base` (§5.5); its bytes stay in history.
pub(super) fn delete_as(call: &Call<'_>, target: &Ref, base: &Revision) -> Result<()> {
    delete_confined(call, target, base, None)
}

/// `delete_as`, of a file that resolves below `within` alone.
pub(super) fn delete_within(
    call: &Call<'_>,
    target: &Ref,
    base: &Revision,
    within: &Ref,
) -> Result<()> {
    delete_confined(call, target, base, Some(within))
}

fn delete_confined(
    call: &Call<'_>,
    target: &Ref,
    base: &Revision,
    within: Option<&Ref>,
) -> Result<()> {
    check(call, Op::Delete, target)?;
    let (root, path) = open_source(call, target)?;
    let keeper = keeper(call, path);
    let named = Entry::new(Ok(Named::No));
    let guards = Guards {
        allow: &writes_file(call, root, &named, Op::Delete),
        check: &confined(target, within, guard(call, root, None)),
        keeper: keeper.as_ref(),
        echo: &echo(call, root),
    };
    let resolved = store::delete_checked(call.ctx, root, target.rel(), base, guards)
        .map_err(|e| walked_error(call, e, &named, target, Op::Delete, None))?;
    wrote(call, &resolved);
    Ok(())
}

/// Whether `resolved` lies at or below `within`, when there is a bound.
fn below(within: Option<&Ref>, resolved: &Ref) -> bool {
    within.is_none_or(|within| {
        resolved.source() == within.source() && resolved.rel().is_within(within.rel())
    })
}

/// `check`, with each Ref that the one asked for resolves to kept below
/// `within`: one that leads elsewhere is refused as a link that leaves
/// the source is. The Ref asked for is the caller's to name, and is
/// checked as it resolves.
fn confined<'c>(
    asked: &'c Ref,
    within: Option<&'c Ref>,
    check: impl Fn(&Ref) -> std::result::Result<(), Rejection> + 'c,
) -> impl Fn(&Ref) -> std::result::Result<(), Rejection> + 'c {
    move |target: &Ref| {
        if target != asked && !below(within, target) {
            return Err(Rejection::Fs(FsError::Forbidden));
        }
        check(target)
    }
}

/// The caller's capability on `target` for `op`.
pub(super) fn check(call: &Call<'_>, op: Op, target: &Ref) -> Result<()> {
    policy::check(call.capability, op, target).map_err(|_| call.refused(target, op))
}

/// The caller's capability to make the file `target`, by a grant that
/// makes files, as `file.create` checks it.
pub(super) fn check_create(call: &Call<'_>, target: &Ref) -> Result<()> {
    policy::check_create(call.capability, target, Makes::Files)
        .map_err(|_| call.refused(target, Op::Create))
}

/// The check for the file a create opens, as it resolves
/// (`spec/capabilities.md` §1): a grant that makes files there, and,
/// where only grants judged at the write allow it, the walk one of them
/// asks finding nothing ([`crate::catalog::walks_find`]). A walk that cannot tell refuses;
/// what it found is kept in `named`, for [`create_error`]. `file.create`,
/// a restore, an undo that makes a file again, and `proposals.accept` of
/// a proposed create each open the file with it.
pub(super) fn makes_file<'c>(
    call: &'c Call<'_>,
    root: &'c Root,
    named: &'c Entry,
) -> impl Fn(&Ref) -> bool + 'c {
    makes_file_as(call, root, named, Making::Own)
}

/// `makes_file`, of a create made as `making` says: a proposed create is
/// judged by the grants that propose it, and the walk is the same
/// (`spec/refs-and-storage.md` §10).
pub(super) fn makes_file_as<'c>(
    call: &'c Call<'_>,
    root: &'c Root,
    named: &'c Entry,
    making: Making,
) -> impl Fn(&Ref) -> bool + 'c {
    writes_file_as(call, root, named, Op::Create, making)
}

/// The check for the file a replace or a delete reaches, as it resolves
/// (`spec/capabilities.md` §1): a grant that allows `op` there, and,
/// where only grants minted for an app inside an app allow it, no folder
/// above that app naming the file as its entry. What the walk found is
/// kept in `named`, for [`write_error`].
pub(super) fn writes_file<'c>(
    call: &'c Call<'_>,
    root: &'c Root,
    named: &'c Entry,
    op: Op,
) -> impl Fn(&Ref) -> bool + 'c {
    writes_file_as(call, root, named, op, Making::Own)
}

/// `writes_file` and `makes_file`, of a write made as `making` says.
pub(super) fn writes_file_as<'c>(
    call: &'c Call<'_>,
    root: &'c Root,
    named: &'c Entry,
    op: Op,
    making: Making,
) -> impl Fn(&Ref) -> bool + 'c {
    move |resolved: &Ref| {
        let walks = policy::walks(call.capability, op, resolved, making.proposed());
        named.set(crate::catalog::walks_find(call.ctx, root, resolved, &walks));
        named.get() == Ok(Named::No)
    }
}

/// How a write is made, and so which grants judge it: the caller's own,
/// or a named agent's kept as a proposal, by a grant that proposes it.
#[derive(Clone, Copy)]
pub(super) enum Making {
    Own,
    Proposed,
}

impl Making {
    fn proposed(self) -> bool {
        matches!(self, Making::Proposed)
    }
}

/// The content check of a write (`spec/refs-and-storage.md` §5.1 step
/// 2), or of a delete without content: a file in an app's `data/` follows
/// its app's rules, a manifest that anyone but the shell writes must be
/// a valid v2 manifest (`spec/mcp.md` §3), and an agent's door makes,
/// changes, or removes no answer where the app says only a window answers
/// it (`spec/format.md` §3.5).
pub(super) fn guard<'c>(
    call: &'c Call<'_>,
    root: &'c Arc<Root>,
    content: Option<&'c [u8]>,
) -> impl Fn(&Ref) -> std::result::Result<(), Rejection> + 'c {
    guard_as(call, root, content, call.principal.kind)
}

/// `guard`, with the rules of the door of `door`, the kind of principal
/// whose bytes they are: an accepted proposal meets its agent's door's
/// rules, whoever accepts it (`spec/refs-and-storage.md` §10).
pub(super) fn guard_as<'c>(
    call: &'c Call<'_>,
    root: &'c Arc<Root>,
    content: Option<&'c [u8]>,
    door: PrincipalKind,
) -> impl Fn(&Ref) -> std::result::Result<(), Rejection> + 'c {
    move |target: &Ref| {
        if let Some(content) = content
            && door != PrincipalKind::Shell
            && target
                .rel()
                .name()
                .is_some_and(|name| fold(name) == fold(manifest::FILE))
        {
            let parsed = Manifest::parse(content);
            if parsed.state != State::Valid {
                let first = parsed.issues.first();
                return Err(Rejection::Schema {
                    pointer: first.and_then(|i| i.at.clone()).unwrap_or_default(),
                    keyword: first
                        .map_or(manifest::code::JSON_INVALID, |i| i.code)
                        .to_owned(),
                });
            }
        }
        window_only(call, root, target, door)?;
        schema::guard(call.ctx, root, target, content)
    }
}

/// Refuses `mcp` and `cli` the create, the replace, and the delete of an
/// answer's file in the outbox of an app whose manifest says that only a
/// window answers it (`spec/format.md` §3.5). Decided by the file's name:
/// a file so named is an answer and an answer is so named, so no write
/// makes, changes, or removes one past a window, whatever it holds.
fn window_only(
    call: &Call<'_>,
    root: &Root,
    target: &Ref,
    door: PrincipalKind,
) -> std::result::Result<(), Rejection> {
    if !matches!(door, PrincipalKind::Mcp | PrincipalKind::Cli)
        || !target
            .rel()
            .name()
            .is_some_and(crate::waiting::is_answer_name)
    {
        return Ok(());
    }
    if crate::waiting::window_only(call.ctx, root, target.rel()).map_err(Rejection::Fs)? {
        return Err(Rejection::WindowOnly);
    }
    Ok(())
}

/// Refuses a create in `data`, an app's `data/` folder, that already holds
/// `DataMaxFiles` files (`spec/limits.md`). The count is taken before the
/// create, so creates at the same moment may each pass it once; it counts
/// wherever `data/` resolves, as the create itself is checked there. A
/// refusal names `op`, the op of the method that creates.
pub(super) fn within_data_files(
    call: &Call<'_>,
    root: &Root,
    data: &Rel,
    target: &Ref,
    op: Op,
) -> Result<()> {
    let (files, _) = root
        .count_files(call.ctx, data, limits::DATA_FILES.value, &|_| true)
        .map_err(|e| fs_error(call, e, Some(target), op))?;
    if files >= limits::DATA_FILES.value {
        return Err(RpcError::too_large(limits::DATA_FILES, files + 1));
    }
    Ok(())
}

/// The `data/` of the innermost app whose `data/` holds `target`. A
/// refusal names `op`, the op of the method that asks.
pub(super) fn data_folder_of(
    call: &Call<'_>,
    root: &Root,
    target: &Ref,
    op: Op,
) -> Result<Option<Rel>> {
    let owners = crate::catalog::data_owners(call.ctx, root, target.rel())
        .map_err(|e| fs_error(call, e, Some(target), op))?;
    Ok(owners
        .last()
        .and_then(|owner| owner.app.join(manifest::DATA).ok()))
}

/// What learns of each write the caller makes to the source at `root`
/// before its change is made, so that the change reaches subscribers as
/// `self` and not the writer, however long the write takes to answer
/// (`spec/events.md` §3). Every write of a caller's passes it to the store.
pub(super) fn echo<'c>(call: &'c Call<'_>, root: &'c Arc<Root>) -> Echoing<'c> {
    call.dispatcher.watch.echo(root, call.principal)
}

/// After a durable write to `resolved`: the search index of its source is
/// stale there. The watch learned of the write from the store, before its change
/// ([`echo`]).
pub(super) fn wrote(call: &Call<'_>, resolved: &Ref) {
    let rels = std::slice::from_ref(resolved.rel());
    call.dispatcher.index.changed(resolved.source(), rels);
}

/// The open root of the target's source, and its native path.
pub(super) fn open_source<'d>(call: &Call<'d>, target: &Ref) -> Result<(&'d Arc<Root>, &'d Path)> {
    let source = call
        .sources
        .iter()
        .find(|s| s.id == *target.source())
        .ok_or_else(RpcError::invalid_ref)?;
    let root = source
        .root
        .as_ref()
        .ok_or_else(|| RpcError::unavailable_source(target.source()))?;
    Ok((root, &source.path))
}

/// The check for the object a store operation opens.
pub(super) fn allow<'c>(call: &'c Call<'_>, op: Op) -> impl Fn(&Ref) -> bool + 'c {
    move |resolved: &Ref| policy::check(call.capability, op, resolved).is_ok()
}

/// History for a write by the caller in the source at `path`.
pub(super) fn keeper<'c>(call: &'c Call<'_>, path: &'c Path) -> Box<dyn Keeper + 'c> {
    match &call.dispatcher.history {
        Some(history) => Box::new(recording(history, call, path)),
        None => Box::new(NoHistory),
    }
}

/// The keeper for one write by the caller: its principal kind, and, as
/// `by`, the name of the agent it was started as, from the command line
/// and never from what it sends (`spec/mcp.md` §2), else the name the CLI
/// or an MCP client declared, or the name the user gave the device that
/// writes or opened the guest that writes, from its record and never from
/// what it sends (decision 40); and, for the CLI or an MCP client, the run
/// it named. A restore and an undo are recorded by it too, the shell's or
/// a device's, an undo's under the run the core mints for it. A page's
/// write outside its app's folder keeps that app, from the instance and
/// never from what the page sends. A write that
/// accepts a proposal keeps, whoever accepts, the agent whose it was and
/// the run it was made in, from its record.
pub(super) fn recording<'h>(
    history: &'h History,
    call: &Call<'_>,
    path: &'h Path,
) -> Recording<'h> {
    let kind = call.principal.kind;
    let device = call.dispatcher.device_name(call.principal);
    let declares = matches!(kind, PrincipalKind::Cli | PrincipalKind::Mcp);
    let by = if declares {
        call.capability
            .agent
            .as_ref()
            .map(|agent| agent.name.as_str())
            .or_else(|| call.ctx.declared())
    } else {
        device.as_deref()
    };
    // Only a `cli` or `mcp` writer names its run; the shell, a guest, and a
    // device name none (`spec/refs-and-storage.md` §8), but an accept keeps
    // the proposal's.
    let proposed = call.ctx.proposed();
    let run = call.ctx.run().filter(|_| declares || proposed.is_some());
    history
        .recording(kind, path)
        .by(by)
        .running(run)
        .proposed(proposed)
        .for_page_of(call.dispatcher.guest_app(call.principal))
}

/// A revision from params the schema already checked.
pub(super) fn revision(text: &str, pointer: &str) -> Result<Revision> {
    Revision::parse(text).ok_or_else(|| RpcError::invalid_params(pointer, "not a revision"))
}

/// Bytes as the reply's content: UTF-8 text when they are valid UTF-8 and
/// base64 was not asked for, else base64.
pub(super) fn encode(bytes: Vec<u8>, asked: Option<Encoding>) -> (Encoding, String) {
    if asked == Some(Encoding::Base64) {
        return (Encoding::Base64, base64(&bytes));
    }
    match String::from_utf8(bytes) {
        Ok(text) => (Encoding::Utf8, text),
        Err(error) => (Encoding::Base64, base64(error.as_bytes())),
    }
}

/// Params content as bytes.
pub(super) fn decode(content: &str, encoding: Option<Encoding>) -> Result<Vec<u8>> {
    Form::of(encoding)
        .bytes(content)
        .ok_or_else(|| RpcError::invalid_params("/content", "not base64"))
}

pub(super) fn fs_error(call: &Call<'_>, error: FsError, target: Option<&Ref>, op: Op) -> RpcError {
    match target {
        Some(target) => RpcError::from_fs(error, target, Some(op), |detail| call.internal(detail)),
        None => RpcError::without_ref(error)
            .unwrap_or_else(|| call.internal(&format!("{}: {error:?}", call.method.name))),
    }
}

/// The form a write's content took, which a conflict answers in
/// (`spec/api.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// UTF-8 text: `file.write` without an encoding, a tool's `text`.
    Utf8,
    /// Bytes as base64: `file.write` with `base64`, a tool's `base64`.
    Base64,
    /// A JSON value, as the file's exact text: a tool's `data`.
    Json,
}

impl Form {
    /// The form of `file.write`'s `encoding`.
    pub(super) fn of(encoding: Option<Encoding>) -> Form {
        match encoding {
            Some(Encoding::Base64) => Form::Base64,
            _ => Form::Utf8,
        }
    }

    /// The bytes `text` carries in this form: UTF-8 text as it is, base64
    /// decoded, a JSON value's exact text re-indented; none for base64
    /// that is not base64.
    pub(super) fn bytes(self, text: &str) -> Option<Vec<u8>> {
        match self {
            Form::Utf8 => Some(text.as_bytes().to_vec()),
            Form::Base64 => from_base64(text),
            Form::Json => Some(jsontext::reindent(text).into_bytes()),
        }
    }

    /// `bytes` in this form, as JSON text: a string, or a JSON value's
    /// exact text (what `arti_read` returns); none when they cannot take
    /// it — text that is not UTF-8, a value that is not JSON.
    fn content(self, bytes: Vec<u8>) -> Option<Box<RawValue>> {
        match self {
            Form::Base64 => serde_json::value::to_raw_value(&base64(&bytes)).ok(),
            Form::Utf8 => {
                let text = String::from_utf8(bytes).ok()?;
                serde_json::value::to_raw_value(&text).ok()
            }
            Form::Json => {
                schema::parse_json(&bytes).ok()?;
                let text = String::from_utf8(bytes).ok()?;
                RawValue::from_string(text.trim().to_owned()).ok()
            }
        }
    }
}

/// The error of a store operation on `target`. A conflict carries the
/// current content only when the request's content had a `form`, the file
/// fits `WriteMaxBytes` — `MCPReadMaxBytes` for the `mcp` principal, which
/// would not be given more by a read — and it can take that form.
pub(super) fn store_error(
    call: &Call<'_>,
    error: StoreError,
    target: &Ref,
    op: Op,
    form: Option<Form>,
) -> RpcError {
    match error {
        StoreError::Fs(fs) => fs_error(call, fs, Some(target), op),
        StoreError::Forbidden => call.refused(target, op),
        StoreError::TooLarge { limit, actual } => RpcError::too_large(limit, actual),
        StoreError::Conflict { current, content } => {
            let shown = |bytes: &Vec<u8>| {
                call.principal.kind != PrincipalKind::Mcp
                    || u64::try_from(bytes.len()).is_ok_and(|len| len <= limits::MCP_READ_MAX_BYTES)
            };
            let content = content
                .filter(shown)
                .zip(form)
                .and_then(|(bytes, form)| form.content(bytes));
            RpcError::conflict(current.as_str(), content)
        }
        StoreError::Rejected(rejection) => rejected(call, rejection, target, op),
    }
}

/// The error of a content check that refused a write.
pub(super) fn rejected(call: &Call<'_>, rejection: Rejection, target: &Ref, op: Op) -> RpcError {
    match rejection {
        Rejection::InvalidJson { offset } => RpcError::invalid_json(offset),
        Rejection::Schema { pointer, keyword } => RpcError::schema_violation(&pointer, &keyword),
        Rejection::ReadOnly => RpcError::refused(Why::ReadOnly, Some(target), Some(op)),
        Rejection::WindowOnly => RpcError::refused(Why::Window, Some(target), Some(op)),
        Rejection::Fs(error) => fs_error(call, error, Some(target), op),
    }
}

mod apps;
#[cfg(test)]
mod bench;
mod cards;
mod catalog;
mod diagnostics;
mod guest;
mod history;
mod inbox;
mod past;
mod proposals;
pub(super) mod propose;
use propose::Guard;
mod settings;
pub(crate) use settings::{AGENTS, days_of_use};
#[cfg(test)]
mod tests;
mod tools;
pub(super) mod undo;
mod waiting;
mod watch;
