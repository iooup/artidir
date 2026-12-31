//! `history.list`, `history.read`, and `history.restore`
//! (`spec/refs-and-storage.md` §8, decision 20, decision 49): what every write
//! through the core kept, listed, one revision of one file read, and put
//! back.

use super::{
    Entry, Result, check, create_error, data_folder_of, echo, encode, fs_error, guard, makes_file,
    open_source, recording, revision, store_error, within_data_files, writes_file, wrote,
};
use crate::catalog::Named;
use crate::history::{Act, Filter, Kept, NameKey, RestoreError, RestoreGuards, declared};
use crate::policy::{self, Makes, Op, PrincipalKind};
use crate::refs::Ref;
use crate::rpc::api::{
    HistoryListParams, HistoryListResult, HistoryListResultEntry, HistoryListResultEntryHistory,
    HistoryListResultEntryOp, HistoryReadParams, HistoryReadResult, HistoryRestoreParams,
    HistoryRestoreResult,
};
use crate::rpc::codec::{parse_rfc3339, rfc3339};
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use serde_json::value::RawValue;

/// Entries `history.list` returns without a `limit`.
const HISTORY_LIST_DEFAULT: u64 = 100;

/// `history.list`: activity newest first, for one Ref or across the
/// available sources (`spec/refs-and-storage.md` §8).
pub(super) fn history_list(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: HistoryListParams = call.params()?;
    let target = params
        .r#ref
        .as_deref()
        .map(|text| call.parse_ref(text))
        .transpose()?;
    let by = params
        .by
        .as_deref()
        .map(|text| {
            declared(text)
                .map(|name| NameKey::of(&name))
                .ok_or_else(|| no_name("/by"))
        })
        .transpose()?;
    let app = params
        .app
        .as_deref()
        .map(|text| call.parse_ref(text))
        .transpose()?;
    let filter = Filter {
        target: target.as_ref(),
        run: params.run.as_deref(),
        by: by.as_ref(),
        app: app.as_ref(),
        since: moment(params.since.as_deref(), "/since", false)?,
        until: moment(params.until.as_deref(), "/until", true)?,
    };
    let Some(history) = &call.dispatcher.history else {
        return reply(&HistoryListResult {
            entries: Vec::new(),
        });
    };
    let limit = usize::try_from(params.limit.unwrap_or(HISTORY_LIST_DEFAULT)).unwrap_or(usize::MAX);
    let root_of = |id: &crate::refs::SourceId| {
        call.source(id)
            .filter(|s| s.root.is_some())
            .map(|s| s.path.clone())
    };
    // What the caller may read, chosen before `limit` counts it; a device
    // is given only what was made under the folder `main` is now, since it
    // holds no grant on any other (decision 40).
    let device = call.principal.kind == PrincipalKind::Device;
    let keep = |found: &Ref, same_root: bool| {
        (same_root || !device) && policy::check(call.capability, Op::Read, found).is_ok()
    };
    let listed = history
        .list(call.ctx, &filter, limit, &root_of, &keep)
        .map_err(|e| fs_error(call, e, target.as_ref(), Op::Read))?;
    let entries = listed
        .into_iter()
        .map(|e| HistoryListResultEntry {
            after: e.after.map(|r| r.to_string()),
            app: e
                .app
                .filter(|app| policy::check(call.capability, Op::Read, app).is_ok())
                .map(|app| app.to_string()),
            at: rfc3339(e.at),
            available: e.available,
            before: e.before.map(|r| r.to_string()),
            by: e.by,
            history: e.history.map(|k| match k {
                Kept::Kept => HistoryListResultEntryHistory::Kept,
                Kept::Skipped => HistoryListResultEntryHistory::Skipped,
            }),
            op: match e.act {
                Act::Create => HistoryListResultEntryOp::Create,
                Act::Write => HistoryListResultEntryOp::Write,
                Act::Delete => HistoryListResultEntryOp::Delete,
                Act::Restore => HistoryListResultEntryOp::Restore,
                Act::Seen => HistoryListResultEntryOp::Seen,
            },
            principal: e.actor,
            proposed: e.proposed,
            r#ref: e.target.to_string(),
            run: e.run,
        })
        .collect();
    reply(&HistoryListResult { entries })
}

/// A moment a filter names, in milliseconds since the epoch: the start of
/// its second, or for the `end` of a span the last millisecond of it, so a
/// record is held by the `at` `history.list` gave it. None when not given.
pub(super) fn moment(text: Option<&str>, pointer: &str, end: bool) -> Result<Option<i64>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let seconds = parse_rfc3339(text)
        .ok_or_else(|| RpcError::invalid_params(pointer, "not an RFC 3339 time"))?;
    let ms = seconds.saturating_mul(1000);
    Ok(Some(if end { ms.saturating_add(999) } else { ms }))
}

/// The refusal of a writer's name that nothing is left of once cleaned.
pub(super) fn no_name(pointer: &str) -> RpcError {
    RpcError::invalid_params(pointer, "names no writer once cleaned")
}

/// `history.read`: the bytes history kept of one revision of a file, as
/// `file.read` gives the file: only a revision recorded for that Ref under
/// its source's current root, whose kept bytes still match their digest,
/// and only of a Ref the caller may read. It records nothing.
pub(super) fn history_read(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: HistoryReadParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    check(call, Op::Read, &target)?;
    let (_, path) = open_source(call, &target)?;
    let wanted = revision(&params.revision, "/revision")?;
    let Some(history) = &call.dispatcher.history else {
        return Err(RpcError::not_found(&target).with_detail("not_recorded"));
    };
    let bytes = history
        .read(call.ctx, path, &target, &wanted)
        .map_err(|e| kept_error(call, e, &target, Op::Read))?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let (encoding, content) = encode(bytes, params.encoding);
    reply(&HistoryReadResult {
        content,
        encoding,
        r#ref: params.r#ref,
        revision: wanted.to_string(),
        size,
    })
}

/// The error of a revision history was asked for: `not_found`, with why,
/// when it is not recorded for that Ref under its source's current root or
/// its bytes are no longer kept.
fn kept_error(call: &Call<'_>, error: RestoreError, target: &Ref, op: Op) -> RpcError {
    match error {
        RestoreError::NotRecorded => RpcError::not_found(target).with_detail("not_recorded"),
        RestoreError::Gone => RpcError::not_found(target).with_detail("gone"),
        RestoreError::Store(e) => store_error(call, e, target, op, None),
    }
}

/// `history.restore`: the recorded bytes back, as a digest-guarded replace
/// or a no-clobber create, each judged as the caller's own `file.write` or
/// `file.create` of the Ref would be: its capability on the Ref asked for
/// and on the file it resolves to, the app's rules, and the content check
/// of that write (decision 54). A device that reads a kept revision and
/// writes it has restored it; the call keeps the guard.
pub(super) fn history_restore(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: HistoryRestoreParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let (root, path) = open_source(call, &target)?;
    let wanted = revision(&params.revision, "/revision")?;
    let base = params
        .base_revision
        .as_deref()
        .map(|text| revision(text, "/baseRevision"))
        .transpose()?;
    let Some(history) = &call.dispatcher.history else {
        return Err(RpcError::unsupported("this core keeps no history"));
    };
    // Without a base the restore is a create, and counts as one; a
    // refusal names `write`, the method's op, as the dispatcher's does.
    if base.is_some() {
        check(call, Op::Write, &target)?;
    } else {
        policy::check_create(call.capability, &target, Makes::Files)
            .map_err(|_| call.refused(&target, Op::Write))?;
        if let Some(data) = data_folder_of(call, root, &target, Op::Write)? {
            within_data_files(call, root, &data, &target, Op::Write)?;
        }
    }
    let named = Entry::new(Ok(Named::No));
    let replaces = writes_file(call, root, &named, Op::Write);
    let creates = makes_file(call, root, &named);
    let opens: &dyn Fn(&Ref) -> bool = if base.is_some() { &replaces } else { &creates };
    let content = |resolved: &Ref, bytes: &[u8]| guard(call, root, Some(bytes))(resolved);
    let guards = RestoreGuards {
        allow: opens,
        check: &content,
        keeper: recording(history, call, path),
        echo: &echo(call, root),
    };
    let written = history
        .restore(call.ctx, root, target.rel(), &wanted, base.as_ref(), guards)
        // A refusal names `write`, the method's op, create or replace.
        .map_err(|e| match e {
            RestoreError::Store(e) => create_error(call, e, &named, &target, Op::Write),
            e => kept_error(call, e, &target, Op::Write),
        })?;
    wrote(call, &written.resolved);
    reply(&HistoryRestoreResult {
        r#ref: params.r#ref,
        revision: written.revision.to_string(),
    })
}
