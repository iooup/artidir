//! `catalog.waiting`, `waiting.answer`, and `waiting.prune`
//! (`spec/api.md` §3,
//! [decision 47](../../../../docs/decisions.md#47-what-waits)),
//! and the bridge's `arti_waiting` (`spec/bridge.md` §4): what waits for
//! the user across the apps in `main:apps`, an answer made once, and a
//! settled answer removed. None grants anything: the list shows no more
//! than a read would, an answer is created as `file.create` creates it,
//! and a removal is a delete like any other. A page the user gave the
//! list reads it under read and list on `main:apps` held for that call
//! alone, and nothing of history.

use super::catalog::{APPS, main_apps};
use super::guest::{app_contract, open_app as open_app_folder};
use super::{
    Result, check, create_within, data_folder_of, delete_within, fs_error, open_source, rejected,
};
use crate::catalog::{self, Item};
use crate::fsroot::{FsError, Kind as FsKind, Root};
use crate::limits::WAITING_FILE;
use crate::limits::as_usize::WAITING_LIST_MAX_ITEMS;
use crate::manifest::{DATA, Manifest, State};
use crate::policy::{self, Grant, Makes, Op, OpSet, PrincipalKind};
use crate::refs::{Ref, Rel, SourceId};
use crate::rpc::api::{
    CatalogWaitingParams, CatalogWaitingResult, DataState, ErrorReason, WaitingAnswerParams,
    WaitingAnswerResult, WaitingApp, WaitingAppWaiting, WaitingItem, WaitingItemAnswer,
    WaitingItemAnswerStatus, WaitingItemKind, WaitingItemOption, WaitingPruneParams,
    WaitingPruneResult,
};
use crate::rpc::codec::rfc3339;
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::{RpcError, Why};
use crate::schema::{self, Memo};
use crate::scope::fold;
use crate::shape::{self, Shape};
use crate::store::{self, Rejection, Revision, StoreError};
use crate::waiting::{self, Given, Kind, Status};
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// The most settled answers one `waiting.prune` removes: the most receipts
/// a receipts file holds, and so the most outbox files that may wait
/// (`spec/format.md` §3.5).
const PRUNE_MAX: usize = 200;

/// The name an answer to nothing would have: what `mayAnswer` asks of the
/// outbox, since the rules that refuse a create there read the name alone
/// and every answer's has this form.
const PROBE: &str = "a-00000000000000000000000000000000.json";

/// The ids the receipts hold, each with its status when it is one of the
/// format's.
type Statuses = HashMap<String, Option<Status>>;

/// An app as listed, and its `data/` as it resolves: the folder of that
/// name, in any spelling a filesystem may treat as the same, directly in
/// the app's folder as it resolves, so a `data/` that is a link holds
/// nothing these calls read or write. `inbox.send` and `catalog.apps`
/// judge an app's inbox by it too.
pub(super) struct App {
    pub(super) listed: Ref,
    pub(super) data: Option<Ref>,
}

impl App {
    /// The app listed as `listed`, whose folder resolves to `resolved`:
    /// its `data/` as it is there, or else where it belongs, which a
    /// `data/` that leads elsewhere never reaches. None when no Ref names
    /// it.
    pub(super) fn new(call: &Call<'_>, root: &Root, listed: Ref, resolved: &Ref) -> Result<App> {
        let (Ok(asked), Ok(belongs)) = (listed.join(DATA), resolved.join(DATA)) else {
            return Ok(App { listed, data: None });
        };
        let data = match root.stat(call.ctx, asked.rel()) {
            Ok(meta)
                if meta.kind == FsKind::Folder
                    && meta.resolved.source() == resolved.source()
                    && meta.resolved.rel().parent().as_ref() == Some(resolved.rel())
                    && meta
                        .resolved
                        .rel()
                        .name()
                        .is_some_and(|name| fold(name) == fold(DATA)) =>
            {
                meta.resolved
            }
            Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
            _ => belongs,
        };
        Ok(App {
            listed,
            data: Some(data),
        })
    }

    /// Whether `resolved`, what a Ref below the app reaches, lies in the
    /// app's `data/`.
    fn holds(&self, resolved: &Ref) -> bool {
        self.data.as_ref().is_some_and(|data| {
            resolved.source() == data.source() && resolved.rel().is_within(data.rel())
        })
    }

    /// Whether `resolved` lies in the app's `data/` and the caller may read
    /// it: what these calls read, as a tile's file is read, from the files
    /// the app's rules apply to (`spec/api.md` §3).
    fn inside(&self, call: &Call<'_>, resolved: &Ref) -> bool {
        self.holds(resolved) && policy::check(call.capability, Op::Read, resolved).is_ok()
    }

    /// `rel`, relative to the app's `data/`, as a Ref below the app as
    /// listed: none when the path is too long to be a Ref.
    pub(super) fn data_ref(&self, rel: &Rel) -> Option<Ref> {
        self.listed
            .join(DATA)
            .and_then(|data| data.join_rel(rel))
            .ok()
    }
}

/// The Refs an app's manifest names for what waits: each absent when its
/// path below the app is too long to be a Ref.
struct Named {
    app: App,
    waiting: Option<Ref>,
    outbox: Option<Ref>,
    receipts: Option<Ref>,
}

impl Named {
    /// What `manifest`, the manifest of `app`, names when it is valid and
    /// names a waiting file.
    fn of(app: App, manifest: &Manifest) -> Option<Named> {
        let waiting = manifest
            .waiting
            .as_ref()
            .filter(|_| manifest.state == State::Valid)?;
        let outbox = manifest.outbox.as_ref();
        Some(Named {
            waiting: app.data_ref(&waiting.file),
            outbox: outbox.and_then(|outbox| app.data_ref(&outbox.folder)),
            receipts: outbox
                .and_then(|outbox| outbox.receipts.as_ref())
                .and_then(|receipts| app.data_ref(receipts)),
            app,
        })
    }

    /// The Ref of the outbox file that answers `item` at `digest`.
    fn answer(&self, item: &str, digest: &str) -> Option<Ref> {
        let name = format!("{}.json", waiting::answer_id(item, digest));
        self.outbox.as_ref()?.join(&name).ok()
    }
}

/// A waiting file as read now: its revision and state when it is there,
/// and its items when it has its shape.
struct Read {
    revision: Option<Revision>,
    state: Option<DataState>,
    items: Vec<waiting::Item>,
}

impl Read {
    /// A file judged without items: by its state, with its revision when
    /// one is known.
    fn judged(revision: Option<Revision>, state: DataState) -> Read {
        Read {
            revision,
            state: Some(state),
            items: Vec::new(),
        }
    }

    /// Nothing known of the file: it is not there, or it was not read.
    fn unknown() -> Read {
        Read {
            revision: None,
            state: None,
            items: Vec::new(),
        }
    }
}

/// The waiting file at `waiting`, read as the list reads it, up to
/// `WaitingFileMaxBytes` and from the app's `data/` alone: nothing about it
/// fails. A request that is stopped answers the stop.
fn read_waiting(
    call: &Call<'_>,
    root: &Arc<Root>,
    app: &App,
    waiting: &Ref,
    memo: &mut Memo,
) -> Result<Read> {
    let inside = |resolved: &Ref| app.inside(call, resolved);
    let read = match store::read(call.ctx, root, waiting.rel(), WAITING_FILE, &inside) {
        Ok(read) => read,
        Err(StoreError::Fs(FsError::NotFound | FsError::NotAFolder)) => return Ok(Read::unknown()),
        Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
        Err(StoreError::TooLarge { .. }) => {
            let revision = match store::revision_of_known(
                call.ctx,
                root,
                waiting.rel(),
                &inside,
                &call.dispatcher.digests,
            ) {
                Ok((revision, _)) => Some(revision),
                Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
                Err(_) => None,
            };
            return Ok(Read::judged(revision, DataState::TooLarge));
        }
        Err(_) => return Ok(Read::judged(None, DataState::Unreadable)),
    };
    let revision = Some(read.revision.clone());
    let Ok(value) = schema::parse_json(&read.bytes) else {
        return Ok(Read::judged(revision, DataState::InvalidJson));
    };
    // Its shape as a reader judges it, whatever name the file it reaches
    // has: the list's keys and bounds rest on it. An item whose options
    // break the rest of the shape is read as unreadable.
    let name = waiting.rel().name().unwrap_or_default();
    let conforms = shape::check_read(Shape::Waiting, name, &value).is_ok()
        && memo
            .conforms(call.ctx, root, &read.resolved, &value)
            .map_err(RpcError::stopped)?;
    if !conforms {
        return Ok(Read::judged(revision, DataState::SchemaMismatch));
    }
    Ok(Read {
        revision,
        state: Some(DataState::Valid),
        items: waiting::items(&value),
    })
}

/// The ids the receipts at `receipts` hold, read leniently: a file that is
/// missing, too large, not JSON, or reaches outside the app's `data/`
/// holds none (`spec/api.md` §3).
fn read_statuses(
    call: &Call<'_>,
    root: &Root,
    app: &App,
    receipts: Option<&Ref>,
) -> Result<Statuses> {
    let Some(receipts) = receipts else {
        return Ok(HashMap::new());
    };
    let inside = |resolved: &Ref| app.inside(call, resolved);
    match store::read(call.ctx, root, receipts.rel(), WAITING_FILE, &inside) {
        Ok(read) => Ok(schema::parse_json(&read.bytes)
            .map(|value| waiting::statuses(&value))
            .unwrap_or_default()),
        Err(StoreError::Fs(FsError::Stopped(stop))) => Err(RpcError::stopped(stop)),
        Err(_) => Ok(HashMap::new()),
    }
}

/// The file at `file` as it resolves, when it is there: a regular file in
/// the app's `data/` that the caller may read. One lookup by name, never a
/// listing.
fn present(call: &Call<'_>, root: &Root, app: &App, file: &Ref) -> Result<Option<Ref>> {
    match root.stat(call.ctx, file.rel()) {
        Ok(meta) if meta.kind == FsKind::File && app.inside(call, &meta.resolved) => {
            Ok(Some(meta.resolved))
        }
        Ok(_) => Ok(None),
        Err(FsError::Stopped(stop)) => Err(RpcError::stopped(stop)),
        Err(_) => Ok(None),
    }
}

/// The folder at `folder` as it resolves, when it is one in the app's
/// `data/`.
fn resolved_folder(call: &Call<'_>, root: &Root, app: &App, folder: &Ref) -> Result<Option<Ref>> {
    match root.stat(call.ctx, folder.rel()) {
        Ok(meta) if meta.kind == FsKind::Folder && app.holds(&meta.resolved) => {
            Ok(Some(meta.resolved))
        }
        Ok(_) => Ok(None),
        Err(FsError::Stopped(stop)) => Err(RpcError::stopped(stop)),
        Err(_) => Ok(None),
    }
}

/// Whether what a create in `folder`, a folder below the app's `data/` as
/// listed, would make stays in that `data/`: the deepest of `folder` and
/// the folders above it up to `data/` that is there is a folder in the
/// app's `data/` as it resolves, or nothing is there yet. A link on the
/// way that leads elsewhere, or that leaves the source or loops, answers
/// no. What else the disk answers, a stop or a refusal of the system
/// above all, is given back: it says nothing of where the way leads.
fn confined(
    call: &Call<'_>,
    root: &Root,
    app: &App,
    folder: &Ref,
) -> std::result::Result<bool, FsError> {
    let Ok(data) = app.listed.join(DATA) else {
        return Ok(false);
    };
    let mut at = folder.rel().clone();
    loop {
        if !at.is_within(data.rel()) {
            return Ok(false);
        }
        match root.stat(call.ctx, &at) {
            Ok(meta) => return Ok(meta.kind == FsKind::Folder && app.holds(&meta.resolved)),
            Err(FsError::NotFound) if at != *data.rel() => match at.parent() {
                Some(up) => at = up,
                None => return Ok(false),
            },
            Err(FsError::NotFound) => return Ok(app.data.is_some()),
            Err(FsError::Forbidden) => return Ok(false),
            Err(error) => return Err(error),
        }
    }
}

/// Why a file the caller would create at `target`, in the folder
/// `folder` below the app's `data/` — an answer in the outbox, before the
/// item is read, or a file an inbox takes — would be refused: its grants
/// on `target`, a way to it that leads out of the app's `data/`, what the
/// disk refuses on that way, as `file.create` would say it, or the app's
/// rules (`spec/format.md` §3.5, §7–8). None when nothing refuses
/// it so far; what only the create can tell — a `data/` that is full, a
/// file already there — is left to it.
pub(super) fn refusal(
    call: &Call<'_>,
    root: &Arc<Root>,
    app: &App,
    folder: &Ref,
    target: &Ref,
    memo: &mut Memo,
) -> Result<Option<RpcError>> {
    if policy::check_create(call.capability, target, Makes::Files).is_err() {
        return Ok(Some(call.refused(target, Op::Create)));
    }
    match confined(call, root, app, folder) {
        Ok(true) => {}
        Ok(false) => return Ok(Some(leads_out(target, Op::Create))),
        Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
        Err(error) => return Ok(Some(fs_error(call, error, Some(target), Op::Create))),
    }
    match memo.guard(call.ctx, root, target, None) {
        Ok(()) => Ok(None),
        Err(Rejection::Fs(FsError::Stopped(stop))) => Err(RpcError::stopped(stop)),
        Err(rejection) => Ok(Some(rejected(call, rejection, target, Op::Create))),
    }
}

/// Whether the caller may answer in the outbox at `outbox`: what
/// [`refusal`] says of an answer there, whose rules read its name alone.
fn may_answer(
    call: &Call<'_>,
    root: &Arc<Root>,
    app: &App,
    outbox: Option<&Ref>,
    memo: &mut Memo,
) -> Result<bool> {
    let Some((outbox, probe)) = outbox.and_then(|o| Some((o, o.join(PROBE).ok()?))) else {
        return Ok(false);
    };
    Ok(refusal(call, root, app, outbox, &probe, memo)?.is_none())
}

/// An answered item, waiting for who made its answer: where it is in the
/// list, its file as it resolves when that is known, and whether the file
/// is there.
struct Asked {
    app: usize,
    item: usize,
    file: Option<Ref>,
    present: bool,
}

/// `catalog.waiting` (`spec/api.md` §3): for each app in `main:apps` whose
/// valid manifest names a waiting file the caller may read, in the order
/// `catalog.apps` lists them, what waits there now. Past
/// `WaitingListMaxItems`, an app's file is not read: it is listed by its
/// Refs, for a window to read.
pub(super) fn catalog_waiting(call: &Call<'_>) -> Result<Box<RawValue>> {
    let _: CatalogWaitingParams = call.params()?;
    reply(&waiting_list(call, true)?)
}

/// `arti_waiting` (`spec/bridge.md` §4): the list `catalog.waiting` gives
/// a window, without who answered and with nothing read from history,
/// for the open guest of `app` when the user gave its app the list on
/// this machine. The app's contract is read at each call, so a list taken
/// back, a manifest that stops asking for it, and another workspace each
/// stop the next read, and a request dropped ends the grant as reading
/// the contract anywhere ends it. The list is read under `read` and `list`
/// on `main:apps` alone, held for this call alone, and the guest's other
/// grants: the guest's capability never holds them, so nothing else it
/// calls reaches what the list was read from, and what the guest may read
/// itself, a bound folder among it, takes the list no further.
///
/// Any caller but a guest is answered `unsupported` before its arguments
/// are read, as `app` names, so no form of them reads otherwise.
pub(super) fn page_waiting(
    call: &Call<'_>,
    app: impl FnOnce() -> Result<Ref>,
) -> Result<Box<RawValue>> {
    if call.principal.kind != PrincipalKind::Guest {
        return Err(RpcError::unsupported(
            "only the desktop host gives a page a list",
        ));
    }
    let app = &app()?;
    // A device's guest holds no list the user gave on the Mac (decision 40).
    let refused = || RpcError::forbidden(Some(app), Some(Op::Read));
    if call.dispatcher.device_behind(call.principal).is_some() {
        return Err(refused());
    }
    let (root, _) = open_source(call, app)?;
    // A page that is no app, a standalone file, asks for no list.
    let folder = open_app_folder(call, root, app, Op::Read).map_err(|error| {
        if error.reason == ErrorReason::Unsupported {
            refused()
        } else {
            error
        }
    })?;
    let contract = app_contract(call, root, &folder, app)?;
    // The page reads it only while the folder at its Ref is the one it
    // came from: another moved there since it opened is not what the user
    // gave the list to.
    if !contract
        .catalog
        .iter()
        .any(|list| list.name == "waiting" && list.granted)
        || call.dispatcher.guest_origin(call.principal) != contract.identity
    {
        return Err(refused());
    }
    let apps = Rel::parse(APPS).map_err(|_| call.internal("the apps folder's rel"))?;
    // What the guest may read and list itself is no reach of the list; what
    // it may create stays, so `mayAnswer` says what it may answer.
    let mut reads = call.capability.clone();
    for grant in &mut reads.grants {
        let kept: Vec<Op> = Op::ALL
            .into_iter()
            .filter(|op| grant.ops.contains(*op) && !matches!(op, Op::Read | Op::List))
            .collect();
        grant.ops = OpSet::of(&kept);
    }
    reads.grants.push(Grant::new(
        SourceId::main(),
        apps,
        OpSet::of(&[Op::Read, Op::List]),
    ));
    let reading = Call {
        capability: &reads,
        ..*call
    };
    reply(&waiting_list(&reading, false)?)
}

/// What waits in each app of `main:apps` the caller may read, as
/// `catalog.waiting` gives it; with `by`, who made each answer, from
/// history.
fn waiting_list(call: &Call<'_>, by: bool) -> Result<CatalogWaitingResult> {
    let (root, apps, mut truncated) = main_apps(call)?;
    let mut memo = Memo::default();
    let mut listed: Vec<WaitingApp> = Vec::new();
    let mut asked: Vec<Asked> = Vec::new();
    let mut left = WAITING_LIST_MAX_ITEMS;
    for item in &apps {
        let Some(named) = named_of(call, root, item)? else {
            continue;
        };
        let readable = named.waiting.as_ref().unwrap_or(&named.app.listed);
        if policy::check(call.capability, Op::Read, readable).is_err() {
            continue;
        }
        let read = match &named.waiting {
            None => Read::judged(None, DataState::Unreadable),
            Some(_) if left == 0 => {
                truncated = true;
                Read::unknown()
            }
            Some(file) => read_waiting(call, root, &named.app, file, &mut memo)?,
        };
        let answerable = read.items.iter().any(|i| i.kind != Kind::See);
        let (statuses, outbox) = match &named.outbox {
            Some(outbox) if answerable => (
                read_statuses(call, root, &named.app, named.receipts.as_ref())?,
                resolved_folder(call, root, &named.app, outbox)?,
            ),
            _ => (HashMap::new(), None),
        };
        let mut items = Vec::new();
        for waiting in &read.items {
            if left == 0 {
                truncated = true;
                break;
            }
            left -= 1;
            let mut shown = shown(waiting);
            if waiting.kind != Kind::See
                && let Some(file) = named.answer(&waiting.id, &waiting.digest)
            {
                let id = waiting::answer_id(&waiting.id, &waiting.digest);
                let there = present(call, root, &named.app, &file)?;
                if there.is_some() || statuses.contains_key(&id) {
                    let status = statuses.get(&id).copied().flatten();
                    let present = there.is_some();
                    let name = format!("{id}.json");
                    let file = there.or_else(|| outbox.as_ref()?.join(&name).ok());
                    shown.answer = Some(WaitingItemAnswer {
                        by: None,
                        id,
                        status: status.map(status_of),
                    });
                    asked.push(Asked {
                        app: listed.len(),
                        item: items.len(),
                        file,
                        present,
                    });
                }
            }
            items.push(shown);
        }
        let may_answer = may_answer(call, root, &named.app, named.outbox.as_ref(), &mut memo)?;
        listed.push(WaitingApp {
            app: named.app.listed.to_string(),
            items,
            may_answer,
            outbox: named.outbox.as_ref().map(ToString::to_string),
            receipts: named.receipts.as_ref().map(ToString::to_string),
            waiting: WaitingAppWaiting {
                r#ref: named.waiting.as_ref().map(ToString::to_string),
                revision: read.revision.map(|r| r.to_string()),
                state: read.state,
            },
        });
    }
    if by {
        answered_by(call, root, &mut listed, &asked)?;
    }
    Ok(CatalogWaitingResult {
        apps: listed,
        truncated,
    })
}

/// What the app `item` names for what waits, when its valid manifest names
/// a waiting file: its manifest read again whole, since a listing keeps no
/// more of it than it shows. An app that went or changed since it was
/// listed is left out, as a later listing would leave it.
fn named_of(call: &Call<'_>, root: &Root, item: &Item) -> Result<Option<Named>> {
    if item
        .manifest
        .as_ref()
        .is_none_or(|m| m.state != State::Valid)
    {
        return Ok(None);
    }
    let folder = match catalog::folder(call.ctx, root, item.target.rel()) {
        Ok(folder) => folder,
        Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
        Err(_) => return Ok(None),
    };
    if !folder.is_app() || folder.resolved() != &item.resolved {
        return Ok(None);
    }
    let app = App::new(call, root, item.target.clone(), &item.resolved)?;
    Ok(Named::of(app, folder.manifest()))
}

/// `answer.by` for each answered item (`spec/api.md` §3): the principal kind of
/// history's record of its file's creation, under the Ref the file
/// resolves to as history keeps it and the source's current root, while the file is there only when that creation left the bytes it
/// holds now. Absent when history has none, or cannot be read: who
/// answered is information, and fails nothing.
fn answered_by(
    call: &Call<'_>,
    root: &Root,
    listed: &mut [WaitingApp],
    asked: &[Asked],
) -> Result<()> {
    let Some(history) = &call.dispatcher.history else {
        return Ok(());
    };
    if asked.is_empty() {
        return Ok(());
    }
    let files: Vec<Ref> = asked.iter().filter_map(|a| a.file.clone()).collect();
    if files.is_empty() {
        return Ok(());
    }
    let root_of = |id: &SourceId| -> Option<PathBuf> {
        call.source(id)
            .filter(|s| s.root.is_some())
            .map(|s| s.path.clone())
    };
    let made = match history.creations(call.ctx, &files, &root_of) {
        Ok(made) => made,
        Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
        Err(_) => return Ok(()),
    };
    let allow = |resolved: &Ref| policy::check(call.capability, Op::Read, resolved).is_ok();
    for one in asked {
        let Some(file) = &one.file else {
            continue;
        };
        let Some((actor, after)) = made.get(file) else {
            continue;
        };
        if one.present {
            let now = match store::revision_of_known(
                call.ctx,
                root,
                file.rel(),
                &allow,
                &call.dispatcher.digests,
            ) {
                Ok((revision, _)) => Some(revision),
                Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
                Err(_) => None,
            };
            if now.is_none() || now != *after {
                continue;
            }
        }
        if let Some(answer) = listed
            .get_mut(one.app)
            .and_then(|app| app.items.get_mut(one.item))
            .and_then(|item| item.answer.as_mut())
        {
            answer.by = Some(*actor);
        }
    }
    Ok(())
}

/// An item as a window is given it: its keys exactly as the file holds
/// them, its text cleaned; one that cannot be read without its options.
fn shown(item: &waiting::Item) -> WaitingItem {
    let readable = item.readable;
    WaitingItem {
        answer: None,
        detail: item.detail.as_deref().and_then(waiting::text),
        digest: item.digest.clone(),
        id: item.id.clone(),
        kind: match item.kind {
            Kind::Allow => WaitingItemKind::Allow,
            Kind::Choose => WaitingItemKind::Choose,
            Kind::Text => WaitingItemKind::Text,
            Kind::See => WaitingItemKind::See,
        },
        multi: item.multi.filter(|_| readable),
        options: item.options.as_ref().filter(|_| readable).map(|options| {
            options
                .iter()
                .map(|option| WaitingItemOption {
                    id: option.id.clone(),
                    text: waiting::one_line(&option.text),
                })
                .collect()
        }),
        since: item.since.clone(),
        title: waiting::one_line(&item.title),
        unreadable: (!readable).then_some(true),
    }
}

fn status_of(status: Status) -> WaitingItemAnswerStatus {
    match status {
        Status::Pending => WaitingItemAnswerStatus::Pending,
        Status::Done => WaitingItemAnswerStatus::Done,
        Status::Failed => WaitingItemAnswerStatus::Failed,
        Status::Refused => WaitingItemAnswerStatus::Refused,
        Status::Expired => WaitingItemAnswerStatus::Expired,
        Status::Unknown => WaitingItemAnswerStatus::Unknown,
    }
}

/// The app at `app`, opened: its source's root, and what its valid
/// manifest names. `forbidden` when the caller may not read it, as asked
/// and as it resolves, whose manifest the call reads; `not_found` when
/// nothing is there or it is no app.
pub(super) fn open_app<'d>(call: &Call<'d>, app: &Ref) -> Result<(&'d Arc<Root>, Manifest, App)> {
    check(call, Op::Read, app)?;
    let (root, _) = open_source(call, app)?;
    let folder = match catalog::folder(call.ctx, root, app.rel()) {
        Ok(folder) => folder,
        Err(FsError::NotFound | FsError::NotAFolder) => return Err(RpcError::not_found(app)),
        Err(error) => return Err(fs_error(call, error, Some(app), Op::Read)),
    };
    if !folder.is_app() {
        return Err(RpcError::not_found(app));
    }
    if policy::check(call.capability, Op::Read, folder.resolved()).is_err() {
        return Err(call.refused(app, Op::Read));
    }
    let opened = App::new(call, root, app.clone(), folder.resolved())?;
    Ok((root, folder.manifest().clone(), opened))
}

/// The refusal of a call kept to an app's `data/` whose way to `target`
/// leads out of it.
fn leads_out(target: &Ref, op: Op) -> RpcError {
    RpcError::refused(Why::Link, Some(target), Some(op))
}

/// `waiting.answer` (`spec/api.md` §3): the outbox file that answers an
/// item at its digest, created as `file.create` creates it, under the id
/// that item and digest give (`spec/format.md` §3.5), and kept to the
/// app's `data/`.
pub(super) fn waiting_answer(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: WaitingAnswerParams = call.params()?;
    let given = match (params.allow, params.choice, params.text) {
        (Some(allow), None, None) => Given::Allow(allow),
        (None, Some(choice), None) => Given::Choice(choice),
        (None, None, Some(text)) => Given::Text(text),
        _ => {
            return Err(RpcError::invalid_params(
                "",
                "one of allow, choice, and text",
            ));
        }
    };
    let app = call.parse_ref(&params.app)?;
    let (root, manifest, opened) = open_app(call, &app)?;
    let not_found = || RpcError::not_found(&app);
    let named = Named::of(opened, &manifest).ok_or_else(not_found)?;
    let (Some(waiting_file), Some(outbox), Some(file), Some(data)) = (
        named.waiting.as_ref(),
        named.outbox.as_ref(),
        named.answer(&params.item, &params.digest),
        named.app.data.clone(),
    ) else {
        return Err(not_found());
    };
    if let Some(refused) = refusal(call, root, &named.app, outbox, &file, &mut Memo::default())? {
        return Err(refused);
    }
    // What the file asks now.
    let read = read_waiting(call, root, &named.app, waiting_file, &mut Memo::default())?;
    let Some(revision) = read
        .revision
        .filter(|_| read.state == Some(DataState::Valid))
    else {
        return Err(RpcError::not_found(waiting_file));
    };
    let item = read
        .items
        .iter()
        .find(|item| item.id == params.item)
        .ok_or_else(|| RpcError::not_found(waiting_file))?;
    if item.digest != params.digest {
        return Err(RpcError::conflict(revision.as_str(), None));
    }
    // Answered already: the file is there, or its receipt is.
    let id = waiting::answer_id(&params.item, &params.digest);
    if present(call, root, &named.app, &file)?.is_some()
        || read_statuses(call, root, &named.app, named.receipts.as_ref())?.contains_key(&id)
    {
        return Err(RpcError::exists(&file));
    }
    if !item.readable {
        return Err(
            RpcError::invalid_params("/item", "an item whose options cannot be read")
                .with_detail("unreadable"),
        );
    }
    waiting::fits(item, &given)
        .map_err(|pointer| RpcError::invalid_params(pointer, "not what the item takes"))?;
    let at = rfc3339(call.dispatcher.now());
    let content = waiting::answer_file(&params.item, &params.digest, &at, &given);
    let revision = create_within(
        call,
        &file,
        &content,
        |root| data_folder_of(call, root, &file, Op::Create),
        &data,
    )?;
    reply(&WaitingAnswerResult {
        r#ref: file.to_string(),
        revision: revision.to_string(),
    })
}

/// `waiting.prune` (`spec/api.md` §3): from the app's outbox, each file of
/// kind `answer` whose receipt is settled, found by its id and never by a
/// listing, read up to `WaitingFileMaxBytes`, each deleted as
/// `file.delete` deletes, under the revision read, kept in history, and
/// kept to the app's `data/`. A file that changed or went since it was
/// read is left for the next call.
pub(super) fn waiting_prune(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: WaitingPruneParams = call.params()?;
    let app = call.parse_ref(&params.app)?;
    let (root, manifest, opened) = open_app(call, &app)?;
    let outbox = manifest
        .outbox
        .as_ref()
        .filter(|_| manifest.state == State::Valid);
    let (Some(outbox), Some(data)) = (outbox, opened.data.clone()) else {
        return Err(RpcError::not_found(&app));
    };
    let folder = opened
        .data_ref(&outbox.folder)
        .ok_or_else(|| RpcError::not_found(&app))?;
    let receipts = outbox
        .receipts
        .as_ref()
        .and_then(|receipts| opened.data_ref(receipts));
    check(call, Op::Delete, &folder)?;
    match confined(call, root, &opened, &folder) {
        Ok(true) => {}
        Ok(false) => return Err(leads_out(&folder, Op::Delete)),
        Err(error) => return Err(fs_error(call, error, Some(&folder), Op::Delete)),
    }
    let mut removed = 0u64;
    for id in settled(call, root, &opened, receipts.as_ref())? {
        let Ok(file) = folder.join(&format!("{id}.json")) else {
            continue;
        };
        let inside = |resolved: &Ref| opened.inside(call, resolved);
        // A prune that stops or fails part way says how many it removed.
        let read = match store::read(call.ctx, root, file.rel(), WAITING_FILE, &inside) {
            Ok(read) => read,
            Err(StoreError::Fs(FsError::Stopped(stop))) => {
                return Err(RpcError::stopped(stop).with_data("removed", &removed));
            }
            Err(_) => continue,
        };
        if !schema::parse_json(&read.bytes).is_ok_and(|value| waiting::is_answer(&value)) {
            continue;
        }
        if remove(call, &file, &read.revision, &data)
            .map_err(|error| error.with_data("removed", &removed))?
        {
            removed += 1;
        }
    }
    reply(&WaitingPruneResult { removed })
}

/// `file` deleted at `base`, kept to `data`: whether it was. A file that
/// changed or went since it was read is left, and is no failure.
pub(super) fn remove(call: &Call<'_>, file: &Ref, base: &Revision, data: &Ref) -> Result<bool> {
    match delete_within(call, file, base, data) {
        Ok(()) => Ok(true),
        Err(error) if matches!(error.reason, ErrorReason::Conflict | ErrorReason::NotFound) => {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// The ids whose receipts are settled, newest first, each once, at most
/// `PRUNE_MAX`: from a receipts file that has its shape alone, since a
/// delete is made on its word. None from one that is missing, too large,
/// not JSON, or not its shape.
fn settled(call: &Call<'_>, root: &Root, app: &App, receipts: Option<&Ref>) -> Result<Vec<String>> {
    let Some(receipts) = receipts else {
        return Ok(Vec::new());
    };
    let inside = |resolved: &Ref| app.inside(call, resolved);
    let read = match store::read(call.ctx, root, receipts.rel(), WAITING_FILE, &inside) {
        Ok(read) => read,
        Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
        Err(_) => return Ok(Vec::new()),
    };
    let Ok(value) = schema::parse_json(&read.bytes) else {
        return Ok(Vec::new());
    };
    let name = receipts.rel().name().unwrap_or_default();
    if shape::check(Shape::Receipts, name, &value).is_err() {
        return Ok(Vec::new());
    }
    let statuses = waiting::statuses(&value);
    let mut seen = HashSet::new();
    Ok(value
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("id").and_then(Value::as_str))
        .filter(|id| seen.insert(*id))
        .filter(|id| matches!(statuses.get(*id), Some(Some(status)) if status.settled()))
        .take(PRUNE_MAX)
        .map(str::to_owned)
        .collect())
}
