//! `diagnostics.report`, `diagnostics.list`, and the `arti_log` tool
//! (`spec/refs-and-storage.md` §9): what an app's guest or view reported,
//! kept per app, rate-limited by `DiagnosticsRateMax` — per guest instance
//! in the desktop host, per app in each MCP host process. What exceeds the
//! rate is dropped, and the reporter is still answered.

use super::guest::{Opened, is_page, open_artifact};
use super::{Result, open_source};
use crate::diag::{Entry, Level};
use crate::limits::DIAGNOSTICS_MAX_ENTRIES;
use crate::policy::{Op, PrincipalKind};
use crate::refs::Ref;
use crate::rpc::api::{
    DiagnosticsListParams, DiagnosticsListResult, DiagnosticsListResultEntry,
    DiagnosticsListResultEntryLevel, DiagnosticsReportParams, DiagnosticsReportParamsLevel,
    DiagnosticsReportResult,
};
use crate::rpc::codec::rfc3339;
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use serde_json::value::RawValue;

/// Records `entry` for the app at `app` (its resolved folder), within the
/// rate for `key`.
pub(super) fn record(call: &Call<'_>, app: &Ref, key: &str, entry: &Entry) -> Result<()> {
    let Some(diagnostics) = &call.dispatcher.diagnostics else {
        return Ok(());
    };
    let (_, path) = open_source(call, app)?;
    if call.dispatcher.diagnostic_allowed(key) {
        diagnostics.record(call.ctx, path, app, entry);
    }
    Ok(())
}

/// The rate key of a report: the guest instance, or the app for others.
pub(super) fn rate_key(call: &Call<'_>, app: &Ref) -> String {
    match call.principal.kind {
        PrincipalKind::Guest => format!("guest {}", call.principal.id),
        _ => format!("app {app}"),
    }
}

/// `diagnostics.report`: a guest's own report, for its app.
pub(super) fn diagnostics_report(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: DiagnosticsReportParams = call.params()?;
    let app = call
        .dispatcher
        .guest_app(call.principal)
        .ok_or_else(|| RpcError::forbidden(None, None))?;
    let entry = Entry {
        at: call.dispatcher.now(),
        level: match params.level {
            DiagnosticsReportParamsLevel::Error => Level::Error,
            DiagnosticsReportParamsLevel::Warning => Level::Warning,
            DiagnosticsReportParamsLevel::Info => Level::Info,
        },
        message: params.message,
        source: params.source,
        line: params.line,
    };
    record(call, &app, &rate_key(call, &app), &entry)?;
    reply(&DiagnosticsReportResult {})
}

/// An entry of `arti_log`'s arguments.
pub(super) fn logged(
    call: &Call<'_>,
    level: &str,
    message: String,
    source: Option<String>,
    line: Option<u64>,
) -> Result<Entry> {
    let level = match level {
        "error" => Level::Error,
        "warning" => Level::Warning,
        "info" => Level::Info,
        _ => {
            return Err(RpcError::invalid_params(
                "/arguments/level",
                "error, warning, or info",
            ));
        }
    };
    Ok(Entry {
        at: call.dispatcher.now(),
        level,
        message,
        source,
        line,
    })
}

/// `diagnostics.list`: what the app at `ref` reported, newest first — or
/// the standalone page at `ref`, which runs as a guest of its own and
/// reports as one, its log kept under the page as resolved.
pub(super) fn diagnostics_list(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: DiagnosticsListParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let (root, path) = open_source(call, &target)?;
    let reporter = match open_artifact(call, root, &target, Op::Read)? {
        Opened::Folder(folder) if folder.is_app() => folder.resolved().clone(),
        Opened::File(page) if is_page(&page) => page,
        _ => return Err(RpcError::unsupported("not an app or an .html file")),
    };
    let limit =
        usize::try_from(params.limit.unwrap_or(DIAGNOSTICS_MAX_ENTRIES)).unwrap_or(usize::MAX);
    let entries = match &call.dispatcher.diagnostics {
        Some(diagnostics) => diagnostics
            .list(call.ctx, path, &reporter, limit)
            .map_err(|e| super::fs_error(call, e, Some(&target), Op::Read))?,
        None => Vec::new(),
    };
    reply(&DiagnosticsListResult {
        entries: entries
            .into_iter()
            .map(|e| DiagnosticsListResultEntry {
                at: rfc3339(e.at),
                level: match e.level {
                    Level::Error => DiagnosticsListResultEntryLevel::Error,
                    Level::Warning => DiagnosticsListResultEntryLevel::Warning,
                    Level::Info => DiagnosticsListResultEntryLevel::Info,
                },
                line: e.line.and_then(|l| i64::try_from(l).ok()),
                message: e.message,
                source: e.source,
            })
            .collect(),
    })
}
