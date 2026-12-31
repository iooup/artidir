//! Typed API errors (`spec/api.md` §5). Every error carries its reason in
//! `data.reason`; no handler returns a bare string. Messages are English
//! prose for logs and never echo a native path; `internal` carries only a
//! correlation id. Each member of `data` is kept as its JSON text, so a
//! value an error carries — a conflict's current JSON content — goes out as
//! the file's exact text, as a result's does (`spec/refs-and-storage.md`
//! §5.4).

use super::api::ErrorReason;
use crate::ctx::Stop;
use crate::fsroot::FsError;
use crate::limits::Limit;
use crate::policy::Op;
use crate::refs::{Ref, SourceId};
use serde::Serialize;
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::BTreeMap;

/// `data.detail` of the `unavailable` a file not on this machine is
/// answered with (`spec/refs-and-storage.md` §3).
pub(crate) const NOT_DOWNLOADED: &str = "not_downloaded";

/// A JSON-RPC error with its reason and data.
#[derive(Debug, Clone)]
pub(crate) struct RpcError {
    pub(crate) reason: ErrorReason,
    pub(crate) message: String,
    /// `data` besides `reason`: each member's JSON text, by name.
    data: BTreeMap<String, Box<RawValue>>,
    /// What an internal error built without the dispatcher says, until the
    /// dispatcher logs it under a correlation id (`Dispatcher::call`).
    unlogged: Option<String>,
}

/// Why a request was `forbidden`: its `data.detail` (`spec/api.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// The caller's grants do not cover the op there.
    NotGranted,
    /// An app keeps the file read-only: it lies in the `data/` of an app
    /// whose manifest is ignored, it is a `.json` file there whose mapped
    /// schema is unavailable, or it is a path in the app's outbox folder
    /// that is no outbox file.
    ReadOnly,
    /// A symlink leaves the source or loops, or what it reaches cannot be
    /// named by a Ref; or, for a call kept to an app's `data/`, it leads
    /// out of it; or, for a list given to an app, it takes the app's entry
    /// out of the app's folder or into its `data/`.
    Link,
    /// The workspace cannot be unmounted.
    Workspace,
    /// The app says that only a window answers it, and an agent's door —
    /// `mcp` or `cli` — made, replaced, or removed a file named as an
    /// answer in its outbox.
    Window,
    /// For a create a grant that makes no app's entry allows, the core
    /// cannot tell the file from an app's entry: a folder at or above it
    /// cannot be read now, its manifest is there and not valid, or the
    /// entry one names is a link that reaches nothing.
    EntryUnknown,
    /// For `source.mount` and `source.setMain`, the folder is, is inside,
    /// or is around another source's folder that opens.
    Overlap,
    /// For `source.mount` and `source.setMain`, where the folder lies
    /// against a source's, or machine state, cannot be told now.
    OverlapUnknown,
    /// For `source.mount` and `source.setMain`, the folder is, is inside,
    /// or is around artidir's machine state.
    MachineState,
    /// A guest of the past asked to write, to reach past its app, or to be
    /// told of a change: the past opens read only (decision 49).
    Past,
}

impl Why {
    fn as_str(self) -> &'static str {
        match self {
            Why::NotGranted => "not_granted",
            Why::ReadOnly => "read_only",
            Why::Link => "link",
            Why::Workspace => "workspace",
            Why::Window => "window",
            Why::EntryUnknown => "entry_unknown",
            Why::Overlap => "overlap",
            Why::OverlapUnknown => "overlap_unknown",
            Why::MachineState => "machine_state",
            Why::Past => "past",
        }
    }
}

/// The text of the error of last resort, when an error cannot be written.
const UNWRITABLE: &str = r#"{"code":-32603,"message":"internal error; see the core's log","data":{"reason":"internal"}}"#;

impl RpcError {
    fn new(reason: ErrorReason, message: &str) -> RpcError {
        RpcError {
            reason,
            message: message.to_owned(),
            data: BTreeMap::new(),
            unlogged: None,
        }
    }

    fn with(self, key: &str, value: impl Into<Value>) -> RpcError {
        match serde_json::value::to_raw_value(&value.into()) {
            Ok(raw) => self.with_raw(key, raw),
            // A `Value` always serializes; nothing is added otherwise.
            Err(_) => self,
        }
    }

    /// Adds `data.<key>`: `value` as JSON. Nothing is added for a value
    /// that does not serialize.
    pub(crate) fn with_data(self, key: &str, value: &impl serde::Serialize) -> RpcError {
        match serde_json::value::to_raw_value(value) {
            Ok(raw) => self.with_raw(key, raw),
            Err(_) => self,
        }
    }

    /// Adds `data.<key>` as the JSON text `raw`, exactly.
    fn with_raw(mut self, key: &str, raw: Box<RawValue>) -> RpcError {
        self.data.insert(key.to_owned(), raw);
        self
    }

    /// The error as a guest hears it for a file in a bound folder
    /// (`spec/bridge.md` §4): the request's name in place of any Ref or
    /// source id, since a guest never learns where the folder is.
    pub(crate) fn veiled(mut self, folder: &str) -> RpcError {
        self.data.remove("ref");
        self.data.remove("source");
        self.with("folder", folder)
    }

    /// The error as a guest hears it for a database: the request's name in
    /// place of any Ref or source id, as [`RpcError::veiled`].
    pub(crate) fn veiled_database(mut self, name: &str) -> RpcError {
        self.data.remove("ref");
        self.data.remove("source");
        self.with("database", name)
    }

    /// `data.detail`, when it is a string.
    pub(crate) fn detail(&self) -> Option<String> {
        let raw = self.data.get("detail")?;
        serde_json::from_str(raw.get()).ok()
    }

    /// Adds `data.detail`.
    pub(crate) fn with_detail(self, detail: &str) -> RpcError {
        self.with("detail", detail)
    }

    /// Adds `data.message`: words a page's author needs, which no code says.
    pub(crate) fn with_message(self, message: &str) -> RpcError {
        self.with("message", message)
    }

    pub(crate) fn invalid_request(message: &str) -> RpcError {
        RpcError::new(ErrorReason::InvalidRequest, message)
    }

    pub(crate) fn unknown_method() -> RpcError {
        RpcError::new(ErrorReason::UnknownMethod, "no such method")
    }

    /// Params that fail the schema, at a JSON Pointer into them.
    pub(crate) fn invalid_params(pointer: &str, message: &str) -> RpcError {
        RpcError::new(ErrorReason::InvalidParams, message).with("pointer", pointer)
    }

    pub(crate) fn invalid_ref() -> RpcError {
        RpcError::new(ErrorReason::InvalidRef, "not a valid Ref")
    }

    /// `forbidden` where the caller's grants fall short (`not_granted`).
    pub(crate) fn forbidden(target: Option<&Ref>, op: Option<Op>) -> RpcError {
        RpcError::refused(Why::NotGranted, target, op)
    }

    /// `forbidden` with `detail` `past`: a guest of the past asked for what
    /// the past never gives (decision 49).
    pub(crate) fn past(target: Option<&Ref>, op: Option<Op>) -> RpcError {
        RpcError::refused(Why::Past, target, op)
    }

    /// `not_found` with `detail` `gone`: history no longer holds what
    /// `target` was, or its bytes (decision 49).
    pub(crate) fn gone(target: &Ref) -> RpcError {
        RpcError::not_found(target).with_detail("gone")
    }

    /// `forbidden` with `detail` `overlap`, for a folder that would give a
    /// file a second Ref (`spec/refs-and-storage.md` §1): the Ref it is
    /// reached at already, where it lies in a source and a Ref names it,
    /// and the ids of the sources it overlaps — the one it lies in, or the
    /// ones it holds.
    pub(crate) fn overlap(at: Option<&Ref>, sources: &[SourceId]) -> RpcError {
        let sources: Vec<String> = sources.iter().map(SourceId::to_string).collect();
        RpcError::refused(Why::Overlap, at, Some(Op::Mount)).with("sources", sources)
    }

    /// `forbidden` for a folder `source.mount` or `source.setMain` cannot
    /// judge: the ids of the sources it cannot be told apart from, and
    /// whether machine state is among what it cannot be told apart from.
    pub(crate) fn overlap_unknown(sources: &[SourceId], machine_state: bool) -> RpcError {
        let sources: Vec<String> = sources.iter().map(SourceId::to_string).collect();
        let error =
            RpcError::refused(Why::OverlapUnknown, None, Some(Op::Mount)).with("sources", sources);
        if machine_state {
            error.with("machineState", true)
        } else {
            error
        }
    }

    /// `forbidden` for a folder that is, is inside, or is around artidir's
    /// machine state, named by no path.
    pub(crate) fn machine_state() -> RpcError {
        RpcError::refused(Why::MachineState, None, Some(Op::Mount))
    }

    /// `forbidden`, saying why.
    pub(crate) fn refused(why: Why, target: Option<&Ref>, op: Option<Op>) -> RpcError {
        let mut error =
            RpcError::new(ErrorReason::Forbidden, "not allowed").with("detail", why.as_str());
        if let Some(target) = target {
            error = error.with("ref", target.to_string());
        }
        if let Some(op) = op {
            error = error.with("op", op.as_str());
        }
        error
    }

    /// Adds `data.proposal`: the caller's own proposal answered it
    /// (decision 50).
    pub(crate) fn with_proposal(self, id: &str) -> RpcError {
        self.with("proposal", id.to_owned())
    }

    pub(crate) fn not_found(target: &Ref) -> RpcError {
        RpcError::new(ErrorReason::NotFound, "nothing is there").with("ref", target.to_string())
    }

    /// `not_found` for an id no proposal the caller sees has, naming
    /// nothing (`spec/refs-and-storage.md` §10).
    pub(crate) fn no_proposal() -> RpcError {
        RpcError::new(ErrorReason::NotFound, "no such proposal")
    }

    pub(crate) fn exists(target: &Ref) -> RpcError {
        RpcError::new(ErrorReason::Exists, "something is already there")
            .with("ref", target.to_string())
    }

    /// `too_large`: the cap by the name `spec/limits.md` gives it, its
    /// value, and what the request came to.
    pub(crate) fn too_large(cap: Limit, actual: u64) -> RpcError {
        RpcError::new(ErrorReason::TooLarge, "above a cap of spec/limits.md")
            .with("cap", cap.name)
            .with("limit", cap.value)
            .with("actual", actual)
    }

    /// A `.json` file in an app's `data/` that is not JSON, at a byte offset.
    pub(crate) fn invalid_json(offset: u64) -> RpcError {
        RpcError::new(ErrorReason::InvalidJson, "not valid JSON").with("offset", offset)
    }

    /// A `.json` file in an app's `data/` that breaks its schema: the JSON
    /// Pointer of the first failure and the keyword that failed.
    pub(crate) fn schema_violation(pointer: &str, keyword: &str) -> RpcError {
        RpcError::new(ErrorReason::SchemaViolation, "the value breaks its schema")
            .with("pointer", pointer)
            .with("keyword", keyword)
    }

    /// `current: { revision, content? }`, with `content` as the JSON text
    /// given: a string, or a JSON value's exact text.
    pub(crate) fn conflict(revision: &str, content: Option<Box<RawValue>>) -> RpcError {
        #[derive(Serialize)]
        struct Current<'a> {
            revision: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            content: Option<Box<RawValue>>,
        }
        let error = RpcError::new(ErrorReason::Conflict, "the base revision is stale");
        match serde_json::value::to_raw_value(&Current { revision, content }) {
            Ok(current) => error.with_raw("current", current),
            Err(_) => error.with("current", serde_json::json!({ "revision": revision })),
        }
    }

    /// `WatchMaxPaths` reached (`spec/limits.md`).
    pub(crate) fn watch_limit() -> RpcError {
        RpcError::new(ErrorReason::WatchLimit, "too many watched paths")
            .with("limit", crate::limits::WATCH_MAX_PATHS)
    }

    /// `busy`: a budget of in-flight work is spent (`spec/api.md` §5).
    pub(crate) fn busy(message: &str) -> RpcError {
        RpcError::new(ErrorReason::Busy, message)
    }

    pub(crate) fn unsupported(message: &str) -> RpcError {
        RpcError::new(ErrorReason::Unsupported, message)
    }

    pub(crate) fn unavailable_source(source: &SourceId) -> RpcError {
        RpcError::new(ErrorReason::Unavailable, "the source root cannot be opened")
            .with("source", source.to_string())
    }

    /// A database that answers nothing now, and why, as `detail`
    /// (`spec/bridge.md` §4): `unavailable`.
    pub(crate) fn database(detail: &str) -> RpcError {
        RpcError::new(ErrorReason::Unavailable, "the database cannot be read now")
            .with_detail(detail)
    }

    /// The volume, or the user's quota on it, is full: `unavailable` with
    /// `detail` `storage_full`, and the Ref when one names the file.
    pub(crate) fn storage_full(target: Option<&Ref>) -> RpcError {
        RpcError::new(ErrorReason::Unavailable, "the volume or its quota is full")
            .with_detail("storage_full")
            .with_ref(target)
    }

    /// The system refuses the access — a read-only volume, the file's
    /// permissions, or macOS's privacy settings: `unavailable` with
    /// `detail` `denied`, and the Ref when one names the file.
    pub(crate) fn denied(target: Option<&Ref>) -> RpcError {
        RpcError::new(ErrorReason::Unavailable, "the system refuses the access")
            .with_detail("denied")
            .with_ref(target)
    }

    fn with_ref(self, target: Option<&Ref>) -> RpcError {
        match target {
            Some(target) => self.with("ref", target.to_string()),
            None => self,
        }
    }

    pub(crate) fn not_downloaded(target: &Ref) -> RpcError {
        RpcError::new(
            ErrorReason::Unavailable,
            "the content is not present locally",
        )
        .with("ref", target.to_string())
        .with("detail", NOT_DOWNLOADED)
    }

    /// A request its context stopped: `unavailable` with `detail` `deadline`
    /// or `cancelled`.
    pub(crate) fn stopped(stop: Stop) -> RpcError {
        let (message, detail) = match stop {
            Stop::DeadlineExceeded => ("the request's deadline passed", "deadline"),
            Stop::Cancelled => ("the request was cancelled", "cancelled"),
        };
        RpcError::new(ErrorReason::Unavailable, message).with("detail", detail)
    }

    /// `internal`, where no dispatcher is at hand to log `detail`: the
    /// dispatcher logs it under a correlation id before it answers. With a
    /// `Call`, `call.internal` logs at once.
    pub(crate) fn bug(detail: &str) -> RpcError {
        RpcError {
            unlogged: Some(detail.to_owned()),
            ..RpcError::new(ErrorReason::Internal, "internal error; see the core's log")
        }
    }

    /// `internal` once logged under `correlation`: `Dispatcher::internal`
    /// alone builds it.
    pub(crate) fn logged(correlation: &str) -> RpcError {
        RpcError::new(ErrorReason::Internal, "internal error; see the core's log")
            .with("correlation", correlation)
    }

    /// What a bug says that has not been logged yet, taken to be logged.
    pub(crate) fn take_unlogged(&mut self) -> Option<String> {
        self.unlogged.take()
    }

    /// The error of a filesystem failure where no Ref names the file —
    /// machine state, a hidden folder — as `from_fs` gives it for a full
    /// volume, a refusal of the system's, or a stopped request; none for a
    /// failure that is a bug.
    pub(crate) fn without_ref(error: FsError) -> Option<RpcError> {
        match error {
            FsError::StorageFull => Some(RpcError::storage_full(None)),
            FsError::Denied => Some(RpcError::denied(None)),
            FsError::Stopped(stop) => Some(RpcError::stopped(stop)),
            _ => None,
        }
    }

    /// The error of a filesystem failure on `target`. An I/O failure without
    /// a better reason is `internal`, which `internal` logs and builds.
    pub(crate) fn from_fs(
        error: FsError,
        target: &Ref,
        op: Option<Op>,
        internal: impl FnOnce(&str) -> RpcError,
    ) -> RpcError {
        match error {
            FsError::Unavailable => RpcError::unavailable_source(target.source()),
            FsError::NotFound => RpcError::not_found(target),
            FsError::Forbidden => RpcError::refused(Why::Link, Some(target), op),
            FsError::IsFolder => RpcError::unsupported("a folder, not a file"),
            FsError::NotAFolder => RpcError::unsupported("a file, not a folder"),
            FsError::NotRegular => RpcError::unsupported("not a regular file"),
            FsError::NotDownloaded => RpcError::not_downloaded(target),
            FsError::Exists => RpcError::exists(target),
            FsError::StorageFull => RpcError::storage_full(Some(target)),
            FsError::Denied => RpcError::denied(Some(target)),
            FsError::Unsupported => {
                RpcError::unsupported("this filesystem cannot rename without replacing")
            }
            FsError::InvalidName => RpcError::invalid_ref(),
            FsError::Stopped(stop) => RpcError::stopped(stop),
            FsError::Io(kind) => internal(&format!("I/O error on {target}: {kind:?}")),
        }
    }

    /// The JSON-RPC error object's text: `data` holds `reason` and each
    /// member's JSON text as it was given, so a JSON value keeps its key
    /// order, number literals, and escapes.
    pub(crate) fn to_text(&self) -> String {
        #[derive(Serialize)]
        struct Object<'a> {
            code: i64,
            message: &'a str,
            data: &'a RawValue,
        }
        let Some(data) = self.data_text() else {
            return UNWRITABLE.to_owned();
        };
        serde_json::to_string(&Object {
            code: self.reason.code(),
            message: &self.message,
            data: &data,
        })
        .unwrap_or_else(|_| UNWRITABLE.to_owned())
    }

    /// The text of `data`: `reason` and each member's JSON text as it was
    /// given.
    pub(crate) fn data_text(&self) -> Option<Box<RawValue>> {
        let reason = serde_json::value::to_raw_value(self.reason.as_str()).ok()?;
        let mut data: BTreeMap<&str, &RawValue> = self
            .data
            .iter()
            .map(|(key, raw)| (key.as_str(), raw.as_ref()))
            .collect();
        data.insert("reason", &reason);
        serde_json::value::to_raw_value(&data).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_keeps_each_member_s_exact_text() {
        let content = RawValue::from_string(r#"{ "z": 1.50, "a": [] }"#.to_owned()).unwrap();
        let text = RpcError::conflict("sha256:ab", Some(content)).to_text();
        assert_eq!(
            text,
            r#"{"code":-32010,"message":"the base revision is stale","data":{"current":{"revision":"sha256:ab","content":{ "z": 1.50, "a": [] }},"reason":"conflict"}}"#
        );
        let bare = RpcError::conflict("sha256:ab", None).to_text();
        assert!(
            bare.contains(r#""current":{"revision":"sha256:ab"}"#),
            "{bare}"
        );
    }

    /// A full volume and a refusal of the system's are `unavailable`, with
    /// the Ref when one names the file, and never `internal`.
    #[test]
    fn what_the_system_refuses_is_unavailable_with_its_detail() {
        let target = Ref::parse("main:notes/a.md").unwrap();
        let bug = |_: &str| -> RpcError { panic!("not a bug") };
        let full = RpcError::from_fs(FsError::StorageFull, &target, Some(Op::Write), bug);
        assert_eq!(
            full.data_text().unwrap().get(),
            r#"{"detail":"storage_full","reason":"unavailable","ref":"main:notes/a.md"}"#
        );
        let denied = RpcError::from_fs(FsError::Denied, &target, Some(Op::Read), bug);
        assert_eq!(denied.detail().as_deref(), Some("denied"));
        assert_eq!(denied.reason, ErrorReason::Unavailable);
        assert_eq!(
            RpcError::denied(None).data_text().unwrap().get(),
            r#"{"detail":"denied","reason":"unavailable"}"#
        );
    }

    #[test]
    fn a_detail_reads_back_and_members_come_in_name_order() {
        let stopped = RpcError::stopped(Stop::Cancelled);
        assert_eq!(stopped.detail().as_deref(), Some("cancelled"));
        assert_eq!(RpcError::unknown_method().detail(), None);
        let text = RpcError::too_large(Limit::new("PinsMax", 10), 11).to_text();
        assert!(
            text.ends_with(
                r#""data":{"actual":11,"cap":"PinsMax","limit":10,"reason":"too_large"}}"#
            ),
            "{text}"
        );
    }
}
