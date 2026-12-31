//! `history.plan` and `history.undo` (`spec/refs-and-storage.md` §8,
//! decision 49): what an undo of a selection would do to each file it
//! wrote, and the undo, each file its own guarded write. There is no
//! transaction (ARCHITECTURE.md I5): the result says what became of each
//! file.

use super::history::{moment, no_name};
use super::{
    Entry, Result, check, check_create, create_error, data_folder_of, echo, entry_refused,
    fs_error, guard, makes_file, open_source, recording, store_error, walked_error,
    within_data_files, writes_file, wrote,
};
use crate::catalog::Named;
use crate::fsroot::{FsError, Root};
use crate::history::{
    History, Losses, NameKey, Reach, RestoreError, RestoreGuards, Selection, Touched, declared,
    undo_run,
};
use crate::limits::{self, as_usize};
use crate::policy::{self, Op, PrincipalKind};
use crate::refs::{Ref, SourceId};
use crate::rpc::api::{
    ErrorReason, HistoryPlanParams, HistoryPlanResult, HistoryPlanResultFile, HistoryUndoParams,
    HistoryUndoResult, HistoryUndoResultFile, JsonObject, UndoState,
};
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::{RpcError, Why};
use crate::store::{self, Guards, Rejection, Revision, StoreError};
use receipts::{Kind, Receipts};
use serde_json::value::RawValue;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

mod receipts;

/// `history.plan`: for each file the selection wrote that the caller may
/// read, what an undo would do, to `HistoryUndoMaxFiles` files. It
/// changes nothing.
pub(super) fn history_plan(call: &Call<'_>) -> Result<Box<RawValue>> {
    let p: HistoryPlanParams = call.params()?;
    let asked = Asked::of(call, p.run, p.by, p.app, p.since, p.until, p.refs)?;
    let Some(history) = &call.dispatcher.history else {
        return reply(&HistoryPlanResult {
            files: Vec::new(),
            truncated: false,
        });
    };
    let mut touched = readable(call, selected(call, history, &asked)?);
    let truncated = touched.len() > as_usize::HISTORY_UNDO_MAX_FILES;
    touched.truncate(as_usize::HISTORY_UNDO_MAX_FILES);
    let receipts = Receipts::of(call, history, &touched)?;
    let held = Held::of(call, history, &asked, &touched)?;
    let mut files = Vec::with_capacity(touched.len());
    for t in &touched {
        let judged = judge(call, history, &receipts, &held, t, &asked)?;
        files.push(HistoryPlanResultFile {
            r#ref: t.target.to_string(),
            state: judged.state,
            before: t.before.as_ref().map(Revision::to_string),
            after: t.after.as_ref().map(Revision::to_string),
            current: judged.current.as_ref().map(Revision::to_string),
            error: judged.error,
        });
    }
    reply(&HistoryPlanResult { files, truncated })
}

/// `history.undo`: each file the selection wrote, put back as the plan
/// says, by its own guarded write, as one new run. A selection past
/// `HistoryUndoMaxFiles` files is refused whole.
pub(super) fn history_undo(call: &Call<'_>) -> Result<Box<RawValue>> {
    let p: HistoryUndoParams = call.params()?;
    let asked = Asked::of(call, p.run, p.by, p.app, p.since, p.until, p.refs)?;
    let Some(history) = &call.dispatcher.history else {
        return Err(RpcError::unsupported("this core keeps no history"));
    };
    let touched = readable(call, selected(call, history, &asked)?);
    let count = u64::try_from(touched.len()).unwrap_or(u64::MAX);
    if count > limits::HISTORY_UNDO_MAX_FILES {
        return Err(RpcError::too_large(limits::HISTORY_UNDO_FILES, count));
    }
    // Gathered before any write: a manifest the undo puts back first
    // changes nothing of what is receipts.
    let receipts = Receipts::of(call, history, &touched)?;
    let held = Held::of(call, history, &asked, &touched)?;
    let run = undo_run();
    let mut files = Vec::with_capacity(touched.len());
    for t in &touched {
        let one = || -> Result<HistoryUndoResultFile> {
            call.ctx.check().map_err(RpcError::stopped)?;
            let judged = judge(call, history, &receipts, &held, t, &asked)?;
            let done = match judged.state {
                UndoState::Restore | UndoState::Remove => put_back(call, history, t, &run)?,
                state => Done {
                    state,
                    revision: None,
                    error: judged.error,
                },
            };
            Ok(HistoryUndoResultFile {
                r#ref: t.target.to_string(),
                state: done.state,
                revision: done.revision.as_ref().map(Revision::to_string),
                error: done.error,
            })
        };
        // An undo that stops or fails part way says what it did: its run,
        // and each file before this one, as its answer would have named
        // them (`spec/refs-and-storage.md` §8).
        let file =
            one().map_err(|error| error.with_data("run", &run).with_data("files", &files))?;
        files.push(file);
    }
    reply(&HistoryUndoResult { run, files })
}

/// A selection as the params give it, checked and cleaned.
struct Asked {
    run: Option<String>,
    by: Option<NameKey>,
    app: Option<Ref>,
    since: Option<i64>,
    until: Option<i64>,
    refs: Option<Vec<Ref>>,
}

impl Asked {
    /// The selection of `run`, or of `by` or of `app` from `since` to
    /// `until`: the schema holds one of them, and a run's selection takes
    /// no name, no app, and no span.
    fn of(
        call: &Call<'_>,
        run: Option<String>,
        by: Option<String>,
        app: Option<String>,
        since: Option<String>,
        until: Option<String>,
        refs: Option<Vec<String>>,
    ) -> Result<Asked> {
        if run.is_some() {
            for (given, pointer) in [
                (&by, "/by"),
                (&app, "/app"),
                (&since, "/since"),
                (&until, "/until"),
            ] {
                if given.is_some() {
                    return Err(RpcError::invalid_params(
                        pointer,
                        "a selection names a run, or a writer or an app from a moment, not both",
                    ));
                }
            }
        }
        let by = by
            .map(|text| {
                declared(&text)
                    .map(|name| NameKey::of(&name))
                    .ok_or_else(|| no_name("/by"))
            })
            .transpose()?;
        let refs = refs
            .map(|texts| texts.iter().map(|text| call.parse_ref(text)).collect())
            .transpose()?;
        Ok(Asked {
            run,
            by,
            app: app.map(|text| call.parse_ref(&text)).transpose()?,
            since: moment(since.as_deref(), "/since", false)?,
            until: moment(until.as_deref(), "/until", true)?,
            refs,
        })
    }

    fn selection(&self) -> Selection<'_> {
        Selection {
            run: self.run.as_deref(),
            by: self.by.as_ref(),
            app: self.app.as_ref(),
            since: self.since,
            until: self.until,
            refs: self.refs.as_deref(),
        }
    }
}

/// Each file the selection wrote under its source's folder, open now or
/// not: a file of a source that cannot be opened is judged `refused`.
fn selected(call: &Call<'_>, history: &History, asked: &Asked) -> Result<Vec<Touched>> {
    let root_of = |id: &crate::refs::SourceId| call.source(id).map(|s| s.path.clone());
    history
        .selected(call.ctx, &asked.selection(), &root_of)
        .map_err(|e| fs_error(call, e, None, Op::Read))
}

/// Of `touched`, the files the caller may read: a device plans and undoes
/// only those, chosen before `HistoryUndoMaxFiles` counts them, so nothing
/// it may not read is named to it (decision 40, decision 54). The shell
/// reads every source it is given, and loses none.
fn readable(call: &Call<'_>, mut touched: Vec<Touched>) -> Vec<Touched> {
    touched.retain(|t| policy::check(call.capability, Op::Read, &t.target).is_ok());
    touched
}

/// What an undo does, or did, to one file, with the file's revision now
/// when it was read, and the refusal of a `refused`.
struct Judged {
    state: UndoState,
    current: Option<Revision>,
    error: Option<JsonObject>,
}

impl Judged {
    fn of(state: UndoState, current: Option<Revision>) -> Judged {
        Judged {
            state,
            current,
            error: None,
        }
    }
}

/// What an undo would do to the file `t` (`spec/refs-and-storage.md` §8),
/// in this order: `refused` when its source cannot be opened, or when the
/// caller may not make the write an undo of it would make (`unwritable`);
/// `receipts` when it is an app's receipts and `named` does not name it;
/// `mixed`; the file read, `refused` when it cannot be or a link stands
/// where the selection wrote; `undone` when it is as it was before; when
/// it is as the selection left it, `remove` a file it made — for a device,
/// only while the selection's is the newest write recorded on it, else
/// `refused` — or `restore`, or `gone` when what it replaced is no longer
/// kept; and otherwise `changed`. Only a stop ends the call.
fn judge(
    call: &Call<'_>,
    history: &History,
    receipts: &Receipts,
    held: &Held,
    t: &Touched,
    asked: &Asked,
) -> Result<Judged> {
    let target = &t.target;
    let (root, path) = match open_source(call, target) {
        Ok(open) => open,
        Err(error) => return refused(call, error, None),
    };
    if let Err(error) = unwritable(call, root, t, asked) {
        return refused(call, error, None);
    }
    let named = asked
        .refs
        .as_ref()
        .is_some_and(|refs| refs.contains(target));
    match receipts.judge(target, named) {
        Some(Kind::Receipts) => return Ok(Judged::of(UndoState::Receipts, None)),
        Some(Kind::Refused(error)) => return refused(call, error, None),
        None => {}
    }
    if t.mixed {
        return Ok(Judged::of(UndoState::Mixed, None));
    }
    let current = match current(call, root, target) {
        Ok(current) => current,
        Err(error) => return refused(call, error, None),
    };
    // What the selection's first record here replaced may be what it left
    // in a record history no longer holds: the state before it is gone.
    if !held.whole(call, history, asked, t, path) {
        let state = if current == t.after {
            UndoState::Gone
        } else {
            UndoState::Changed
        };
        return Ok(Judged::of(state, current));
    }
    if current == t.before {
        return Ok(Judged::of(UndoState::Undone, current));
    }
    if current != t.after {
        return Ok(Judged::of(UndoState::Changed, current));
    }
    let Some(before) = &t.before else {
        // A device removes only what the run left as the newest write on
        // the file, not only its bytes (decision 54).
        if held.written_since.contains(&target.to_string()) {
            let error = RpcError::refused(Why::NotGranted, Some(target), Some(Op::Delete));
            return refused(call, error, current);
        }
        return Ok(Judged::of(UndoState::Remove, current));
    };
    match history.read(call.ctx, path, target, before) {
        Ok(_) => Ok(Judged::of(UndoState::Restore, current)),
        Err(RestoreError::NotRecorded | RestoreError::Gone) => {
            Ok(Judged::of(UndoState::Gone, current))
        }
        Err(RestoreError::Store(e)) => {
            let error = store_error(call, e, target, Op::Read, None);
            refused(call, error, current)
        }
    }
}

/// The refusal the caller's own call would meet on the write an undo of
/// `t` makes, judged on the Ref the selection wrote before the file is
/// read (decision 54): `file.write`'s where a file is put back,
/// `file.create`'s where one the selection deleted is made again, and a
/// delete's where one it made is removed, each with its walk. The shell holds every op, and
/// is never refused here. A device holds `delete` only in the `data/` of
/// an app it may write, and removes there only a file a run it selects
/// made: under a selection by name, the delete is not granted. The
/// write itself is checked again, on the file as it resolves.
fn unwritable(call: &Call<'_>, root: &Root, t: &Touched, asked: &Asked) -> Result<()> {
    let target = &t.target;
    match (&t.before, &t.after) {
        (Some(_), Some(_)) => {
            check(call, Op::Write, target)?;
            entry_refused(call, root, target, Op::Write)
        }
        (Some(_), None) => {
            check_create(call, target)?;
            entry_refused(call, root, target, Op::Create)
        }
        (None, Some(_)) => {
            check(call, Op::Delete, target)?;
            entry_refused(call, root, target, Op::Delete)?;
            if call.principal.kind == PrincipalKind::Device && asked.run.is_none() {
                return Err(RpcError::refused(
                    Why::NotGranted,
                    Some(target),
                    Some(Op::Delete),
                ));
            }
            Ok(())
        }
        (None, None) => Ok(()),
    }
}

/// What history holds of a selection's records, read once for all its
/// files: for a run, which runs lost records, and, for a device, the
/// files written since the run's last write on them; for a writer or an
/// app from a moment, each source's reach.
struct Held {
    losses: Option<Losses>,
    reach: HashMap<SourceId, Reach>,
    written_since: HashSet<String>,
}

impl Held {
    fn of(call: &Call<'_>, history: &History, asked: &Asked, touched: &[Touched]) -> Result<Held> {
        let mut held = Held {
            losses: None,
            reach: HashMap::new(),
            written_since: HashSet::new(),
        };
        if asked.run.is_some() {
            held.losses = Some(history.losses(call.ctx));
            if call.principal.kind == PrincipalKind::Device {
                // Only a file the run made may be removed.
                let made: Vec<Touched> = touched
                    .iter()
                    .filter(|t| t.before.is_none())
                    .cloned()
                    .collect();
                let root_of = |id: &SourceId| call.source(id).map(|s| s.path.clone());
                held.written_since = history
                    .written_since(call.ctx, &asked.selection(), &made, &root_of)
                    .map_err(|e| fs_error(call, e, None, Op::Read))?;
            }
            return Ok(held);
        }
        for t in touched {
            let source = t.target.source();
            if held.reach.contains_key(source) {
                continue;
            }
            let Ok((_, path)) = open_source(call, &t.target) else {
                continue;
            };
            let reach = history
                .reach(call.ctx, source, path)
                .map_err(|e| fs_error(call, e, None, Op::Read))?;
            held.reach.insert(source.clone(), reach);
        }
        Ok(held)
    }

    /// Whether history holds every record the selection made on the file
    /// `t` under the root at `path` (`spec/refs-and-storage.md` §8): none
    /// of them made under another folder of its source; for a run, none
    /// on the file that a prune took; for a writer or an app from a moment, no prune
    /// that took a record of the file at or after that moment.
    fn whole(
        &self,
        call: &Call<'_>,
        history: &History,
        asked: &Asked,
        t: &Touched,
        path: &std::path::Path,
    ) -> bool {
        if t.elsewhere {
            return false;
        }
        if let (Some(run), Some(losses)) = (&asked.run, &self.losses) {
            return !losses.taken(history, call.ctx, path, &t.target, run);
        }
        let Some(source) = self.reach.get(t.target.source()) else {
            return false;
        };
        let reach = history.reach_within(call.ctx, *source, &t.target, path);
        let since = asked
            .since
            .map_or(0, |since| u64::try_from(since).unwrap_or(0));
        reach.moment().is_none_or(|moment| moment < since)
    }
}

/// `refused`, with `error`'s data; or, when the request was stopped, the
/// stop, which ends the call.
fn refused(call: &Call<'_>, error: RpcError, current: Option<Revision>) -> Result<Judged> {
    call.ctx.check().map_err(RpcError::stopped)?;
    Ok(Judged {
        state: UndoState::Refused,
        current,
        error: Some(data(&error)),
    })
}

/// An error's `data`: its `reason` and the fields `spec/api.md` §5 gives
/// it.
fn data(error: &RpcError) -> JsonObject {
    error
        .data_text()
        .and_then(|text| serde_json::from_str(text.get()).ok())
        .unwrap_or_else(|| {
            let mut data = JsonObject::new();
            data.insert("reason".into(), "internal".into());
            data
        })
}

/// The revision of the file at `target` now: none when there is no file.
/// A Ref that resolves elsewhere now — a link put where the selection
/// wrote — is refused as a link is.
fn current(
    call: &Call<'_>,
    root: &Root,
    target: &Ref,
) -> std::result::Result<Option<Revision>, RpcError> {
    let only_here = |resolved: &Ref| resolved == target;
    match store::read(call.ctx, root, target.rel(), limits::READ, &only_here) {
        Ok(read) => Ok(Some(read.revision)),
        Err(StoreError::Fs(FsError::NotFound)) => Ok(None),
        Err(StoreError::Forbidden) => {
            Err(RpcError::refused(Why::Link, Some(target), Some(Op::Read)))
        }
        Err(e) => Err(store_error(call, e, target, Op::Read, None)),
    }
}

/// What an undo did to one file.
pub(super) struct Done {
    pub(super) state: UndoState,
    pub(super) revision: Option<Revision>,
    pub(super) error: Option<JsonObject>,
}

/// Puts `t` back: `before` in place of `after`, a create that clobbers
/// nothing when the selection deleted the file, or a delete of the file
/// it made, guarded by `after`; each checked as the caller's own write is,
/// recorded as the caller's — the shell's, or a device's under the name
/// the user gave it — in `run`, and only at the Ref the selection wrote.
/// A conflict, a file made since, or one gone since is `changed`; another
/// refusal is `refused`.
pub(super) fn put_back(call: &Call<'_>, history: &History, t: &Touched, run: &str) -> Result<Done> {
    let target = &t.target;
    let (root, path) = match open_source(call, target) {
        Ok(open) => open,
        Err(error) => {
            call.ctx.check().map_err(RpcError::stopped)?;
            return Ok(Done {
                state: UndoState::Refused,
                revision: None,
                error: Some(data(&error)),
            });
        }
    };
    let keeper = recording(history, call, path).running(Some(run));
    let outcome = match &t.before {
        Some(before) => restore(call, history, root, t, before, keeper),
        None => remove(call, root, t, &keeper),
    };
    match outcome {
        Ok((state, revision)) => Ok(Done {
            state,
            revision,
            error: None,
        }),
        Err(error) => {
            call.ctx.check().map_err(RpcError::stopped)?;
            let state = match error.reason {
                ErrorReason::Conflict | ErrorReason::Exists | ErrorReason::NotFound => {
                    UndoState::Changed
                }
                _ => UndoState::Refused,
            };
            let error = (state == UndoState::Refused).then(|| data(&error));
            Ok(Done {
                state,
                revision: None,
                error,
            })
        }
    }
}

/// The content check of a write the undo makes at `target` alone: a Ref
/// that resolves elsewhere is refused as a link is.
fn only_at(target: &Ref, resolved: &Ref) -> std::result::Result<(), Rejection> {
    if resolved == target {
        Ok(())
    } else {
        Err(Rejection::Fs(FsError::Forbidden))
    }
}

/// `before` written back: a replace guarded by `after`, checked as
/// `file.write` is, or, when the selection deleted the file, a create that
/// clobbers nothing, checked as `file.create` is and counted as a create
/// in an app's `data/`.
fn restore(
    call: &Call<'_>,
    history: &History,
    root: &Arc<Root>,
    t: &Touched,
    before: &Revision,
    keeper: crate::history::Recording<'_>,
) -> std::result::Result<(UndoState, Option<Revision>), RpcError> {
    let target = &t.target;
    let op = if t.after.is_some() {
        check(call, Op::Write, target)?;
        Op::Write
    } else {
        check_create(call, target)?;
        if let Some(data) = data_folder_of(call, root, target, Op::Create)? {
            within_data_files(call, root, &data, target, Op::Create)?;
        }
        Op::Create
    };
    let check = |resolved: &Ref, bytes: &[u8]| {
        only_at(target, resolved)?;
        guard(call, root, Some(bytes))(resolved)
    };
    let named = Entry::new(Ok(Named::No));
    let replaces = writes_file(call, root, &named, Op::Write);
    let creates = makes_file(call, root, &named);
    let opens: &dyn Fn(&Ref) -> bool = if t.after.is_some() {
        &replaces
    } else {
        &creates
    };
    let guards = RestoreGuards {
        allow: opens,
        check: &check,
        keeper,
        echo: &echo(call, root),
    };
    match history.restore(
        call.ctx,
        root,
        target.rel(),
        before,
        t.after.as_ref(),
        guards,
    ) {
        Ok(written) => {
            wrote(call, &written.resolved);
            Ok((UndoState::Restore, Some(written.revision)))
        }
        Err(RestoreError::NotRecorded | RestoreError::Gone) => Ok((UndoState::Gone, None)),
        Err(RestoreError::Store(e)) => Err(create_error(call, e, &named, target, op)),
    }
}

/// The file the selection made, deleted at `after` as `file.delete`
/// deletes: its bytes stay in history.
fn remove(
    call: &Call<'_>,
    root: &Arc<Root>,
    t: &Touched,
    keeper: &crate::history::Recording<'_>,
) -> std::result::Result<(UndoState, Option<Revision>), RpcError> {
    let target = &t.target;
    let Some(after) = &t.after else {
        return Ok((UndoState::Undone, None));
    };
    check(call, Op::Delete, target)?;
    let check = |resolved: &Ref| {
        only_at(target, resolved)?;
        guard(call, root, None)(resolved)
    };
    let named = Entry::new(Ok(Named::No));
    let guards = Guards {
        allow: &writes_file(call, root, &named, Op::Delete),
        check: &check,
        keeper,
        echo: &echo(call, root),
    };
    let resolved = store::delete_checked(call.ctx, root, target.rel(), after, guards)
        .map_err(|e| walked_error(call, e, &named, target, Op::Delete, None))?;
    wrote(call, &resolved);
    Ok((UndoState::Remove, None))
}
