//! `tool.call`: the bridge tools of `spec/bridge.md` §4 and, for the `mcp`
//! principal, their `{ ref }` forms, `arti_inspect`, `arti_check`, and
//! `arti_update_app` (`spec/mcp.md` §3). The core runs every tool; the op checked is the
//! tool's own, on every Ref it touches, before it runs.
//!
//! In the `{ app, file }` form, `file` is a rel inside the folder of `app`,
//! and that app's rules apply: read the folder, write only `data/`. A guest
//! names only its own app. JSON content travels as its exact text: a read
//! returns the file's value as written, and a save writes the value's text
//! re-indented, so key order and number literals survive
//! (`spec/refs-and-storage.md` §5.4).
//!
//! In the folder form, `{ app, folder, file }`, a guest names a request of
//! its manifest, and `file` is a rel inside the folder the user bound to
//! it when the instance opened (`spec/format.md` §3.3). That form reads,
//! lists, and opens a file, and writes where the user let it, and neither
//! a result nor an error tells the guest where the folder is.
//!
//! `arti_query` names a database of the manifest the same way, and hears
//! no more of where its file is (`spec/format.md` §3.11).

use super::apps::issues_of;
use super::catalog::{catalog_list, paged};
use super::guest::{Opened as Artifact, artifact_inspect, is_page, open_app, open_artifact};
use super::propose::{
    self, Guard, Outcome, create_or_propose, delete_or_propose, replace_or_propose,
};
use super::{
    Form, Result, allow, check, downloading, encode, fs_error, open_source, past, revision,
    store_error,
};
use crate::fsroot::{Bounds, EntryKind, FsError, Kind as FsKind, Listing, OpenDir, Root, Unlisted};
use crate::jsontext::{self, PointerError};
use crate::limits::as_usize;
use crate::limits::{self, Limit};
use crate::manifest::{DATA, in_data};
use crate::policy::{self, Op, PrincipalKind};
use crate::refs::{Ref, Rel};
use crate::report;
use crate::rpc::api::Encoding;
use crate::rpc::codec::rfc3339;
use crate::rpc::dispatch::{Call, PAST_TOOLS, reply};
use crate::rpc::error::{NOT_DOWNLOADED, RpcError, Why};
use crate::schema;
use crate::scope::Pattern;
use crate::store::{self, Rejection, Revision};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(Deserialize)]
struct ToolCall<'a> {
    name: String,
    #[serde(borrow)]
    arguments: BTreeMap<String, &'a RawValue>,
}

/// A tool's arguments, each kept as its exact text.
struct Args<'a>(BTreeMap<String, &'a RawValue>);

impl<'a> Args<'a> {
    fn invalid(key: &str, why: &str) -> RpcError {
        RpcError::invalid_params(&format!("/arguments/{key}"), why)
    }

    fn raw(&self, key: &str) -> Option<&'a RawValue> {
        self.0.get(key).copied()
    }

    fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    fn text(&self, key: &str) -> Result<Option<String>> {
        match self.raw(key) {
            None => Ok(None),
            Some(raw) => serde_json::from_str::<String>(raw.get())
                .map(Some)
                .map_err(|_| Args::invalid(key, "a string")),
        }
    }

    fn required(&self, key: &str) -> Result<String> {
        self.text(key)?
            .ok_or_else(|| Args::invalid(key, "required"))
    }

    fn texts(&self, key: &str) -> Result<Option<Vec<String>>> {
        match self.raw(key) {
            None => Ok(None),
            Some(raw) => serde_json::from_str::<Vec<String>>(raw.get())
                .map(Some)
                .map_err(|_| Args::invalid(key, "a list of strings")),
        }
    }

    /// `baseRevision`: null to create, a revision to replace.
    fn base(&self) -> Result<Option<Revision>> {
        let raw = self
            .raw("baseRevision")
            .ok_or_else(|| Args::invalid("baseRevision", "required: a revision, or null"))?;
        if raw.get().trim() == "null" {
            return Ok(None);
        }
        let text: String = serde_json::from_str(raw.get())
            .map_err(|_| Args::invalid("baseRevision", "a revision, or null"))?;
        revision(&text, "/arguments/baseRevision").map(Some)
    }
}

/// `tool.call`.
pub(super) fn tool_call(call: &Call<'_>) -> Result<Box<RawValue>> {
    let parsed: ToolCall<'_> = serde_json::from_str(call.params.get())
        .map_err(|_| RpcError::invalid_params("/arguments", "an object"))?;
    if !PAST_TOOLS.contains(&parsed.name.as_str())
        && call.dispatcher.guest_past(call.principal).is_some()
    {
        return Err(RpcError::past(None, None));
    }
    let args = Args(parsed.arguments);
    // A request with a key is the desktop host's to send, through
    // `artidir-keys send` once `guest.key` says the guest holds the key:
    // the core carries none, for a guest or `mcp` alike, whatever its
    // arguments (`spec/bridge.md` §4).
    if parsed.name == "arti_send" {
        return Err(RpcError::unsupported(
            "the desktop host sends a request with a key; the core carries none",
        ));
    }
    if args.has("folder") {
        folder_form(call, &parsed.name)?;
    }
    match parsed.name.as_str() {
        "arti_read" => read(call, &args),
        "arti_read_many" => read_many(call, &args),
        "arti_save" => save(call, &args),
        "arti_delete" => delete(call, &args),
        "arti_list" => list(call, &args),
        "arti_open" => open(call, &args),
        "arti_query" => query(call, &args),
        "arti_waiting" => super::waiting::page_waiting(call, || named_app(call, &args)),
        "arti_log" => log(call, &args),
        "arti_update_app" => update_app(call, &args),
        "arti_inspect" => inspect(call, &args),
        "arti_check" => check_report(call, &args),
        _ => Err(RpcError::invalid_params("/name", "not a tool")),
    }
}

/// Whether `tool` has a folder form for this caller (`spec/bridge.md` §4).
/// Only the desktop host binds folders, so only a guest has one; it reads,
/// lists, and opens a file, and saves and deletes one where the user let
/// the app write.
fn folder_form(call: &Call<'_>, tool: &str) -> Result<()> {
    if call.principal.kind != PrincipalKind::Guest {
        return Err(RpcError::unsupported("only the desktop host binds folders"));
    }
    match tool {
        "arti_read" | "arti_read_many" | "arti_list" | "arti_open" | "arti_save"
        | "arti_delete" => Ok(()),
        _ => Err(Args::invalid("folder", "this tool has no folder form")),
    }
}

/// What a tool call names its files in: an app folder, under that app's
/// rules, or the folder bound to one of its app's requests.
enum Within {
    App(Ref),
    Bound { name: String, folder: Ref },
}

impl Within {
    /// What a call names its files in, when it names one: `{ app, folder }`
    /// or `{ app }`. A call that names neither names Refs, which only
    /// `mcp` may.
    fn of(call: &Call<'_>, args: &Args<'_>) -> Result<Option<Within>> {
        if args.has("folder") {
            let (name, folder) = bound(call, args)?;
            return Ok(Some(Within::Bound { name, folder }));
        }
        if args.has("app") {
            return named_app(call, args).map(|app| Some(Within::App(app)));
        }
        Ok(None)
    }

    /// The file whose rel `text` names in here.
    fn target(&self, text: &str) -> Result<Target> {
        match self {
            Within::App(app) => {
                let (file, target) = inside(app, text)?;
                Ok(Target::App {
                    app: app.clone(),
                    file,
                    target,
                })
            }
            Within::Bound { name, folder } => {
                let (file, target) = inside(folder, text)?;
                Ok(Target::Bound {
                    name: name.clone(),
                    file,
                    target,
                })
            }
        }
    }
}

/// Where a tool acts, in the form its call named it.
enum Target {
    /// `{ app, file }`: `file` inside the app folder, under that app's
    /// rules.
    App { app: Ref, file: Rel, target: Ref },
    /// `{ app, folder, file }`: `file` inside the folder bound to the
    /// request `name`.
    Bound {
        name: String,
        file: Rel,
        target: Ref,
    },
    /// `{ ref }`, for `mcp`.
    Ref(Ref),
}

impl Target {
    /// What the tool acts on.
    fn target(&self) -> &Ref {
        match self {
            Target::App { target, .. } | Target::Bound { target, .. } | Target::Ref(target) => {
                target
            }
        }
    }

    /// Names the target in a result as its call named it: `folder` and
    /// `file` in the folder form, `file` in the app form, `ref` else.
    fn named(&self) -> Named {
        match self {
            Target::App { file, .. } => Named {
                folder: None,
                file: Some(file.to_string()),
                target: None,
            },
            Target::Bound { name, file, .. } => Named {
                folder: Some(name.clone()),
                file: Some(file.to_string()),
                target: None,
            },
            Target::Ref(target) => Named {
                folder: None,
                file: None,
                target: Some(target.to_string()),
            },
        }
    }

    /// Whether the target may be one its form writes: the app form's
    /// `file` lies under `data/` as written; in the other forms the
    /// caller's grants alone say.
    fn may_be_written(&self) -> bool {
        match self {
            Target::App { file, .. } => {
                let mut segments = file.segments();
                segments.next() == Some(DATA) && segments.next().is_some()
            }
            Target::Bound { .. } | Target::Ref(_) => true,
        }
    }

    /// An error about this target as its caller may hear it: in the folder
    /// form, without the Ref.
    fn veil(&self, error: RpcError) -> RpcError {
        match self {
            Target::Bound { name, .. } => error.veiled(name),
            Target::App { .. } | Target::Ref(_) => error,
        }
    }
}

/// How a result names its target (`Target::named`).
#[derive(Serialize)]
struct Named {
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    target: Option<String>,
}

/// The folder a guest's call names: the one bound to that request of its
/// own app when the instance opened. A name with no binding is forbidden,
/// and its error, like every error of the folder form, names the request
/// and no Ref.
fn bound(call: &Call<'_>, args: &Args<'_>) -> Result<(String, Ref)> {
    named_app(call, args)?;
    let name = args.required("folder")?;
    match call.capability.folder(&name) {
        Some(folder) => Ok((name, folder)),
        None => Err(RpcError::forbidden(None, None).veiled(&name)),
    }
}

/// How often `arti_query` looks at its file again, when another took its
/// place between the core's look and the statement's.
const QUERY_ATTEMPTS: usize = 3;

/// How long past `QueryMaxMs` the host gives `artidir-query` to end by
/// itself.
const QUERY_GRACE: Duration = Duration::from_millis(1_000);

/// What `artidir-query` answers (`query/README.md`).
#[derive(Deserialize)]
struct Answered<'a> {
    #[serde(borrow)]
    columns: Option<&'a RawValue>,
    #[serde(borrow)]
    rows: Option<&'a RawValue>,
    truncated: Option<bool>,
    error: Option<String>,
    message: Option<String>,
}

/// The rows of one `arti_query`.
#[derive(Serialize)]
struct Rows<'a> {
    database: &'a str,
    columns: &'a RawValue,
    rows: &'a RawValue,
    truncated: bool,
}

/// `arti_query`: one read-only statement on the database of the request
/// `database` of the guest's own app (`spec/bridge.md` §4). The core
/// decides that the guest may, and finds the file; the host's
/// `artidir-query` opens it, runs the statement, and bounds it
/// (decision 61). Neither the answer nor an error tells where the file is.
fn query(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    if call.principal.kind != PrincipalKind::Guest {
        return Err(RpcError::unsupported("no database is read here"));
    }
    named_app(call, args)?;
    let name = args.required("database")?;
    let sql = args.required("sql")?;
    let long = u64::try_from(sql.len()).unwrap_or(u64::MAX);
    if long > limits::QUERY_SQL.value {
        return Err(RpcError::too_large(limits::QUERY_SQL, long));
    }
    let params = query_params(args)?;
    let veil = |error: RpcError| error.veiled_database(&name);
    let file = call
        .capability
        .database(&name)
        .ok_or_else(|| veil(RpcError::forbidden(None, Some(Op::Query))))?;
    let Some(runs) = &call.dispatcher.query else {
        return Err(RpcError::unsupported("no database is read here"));
    };
    for _ in 0..QUERY_ATTEMPTS {
        let (path, identity) = database_file(call, &file).map_err(veil)?;
        let request = serde_json::json!({
            "path": path,
            "device": identity.0,
            "inode": identity.1,
            "sql": sql,
            "params": params,
        });
        let within = Duration::from_millis(limits::QUERY_MAX_MS) + QUERY_GRACE;
        let answer = runs(request.to_string().as_bytes(), within, &|| {
            call.ctx.check().is_ok()
        });
        // A request stopped meanwhile answers that, and no rows.
        call.ctx.check().map_err(RpcError::stopped)?;
        let answer = answer.map_err(|error| {
            if error.kind() == std::io::ErrorKind::TimedOut {
                veil(RpcError::database("timed_out"))
            } else {
                RpcError::bug(&format!("the query program: {error}"))
            }
        })?;
        let answer: Answered<'_> = serde_json::from_slice(&answer)
            .map_err(|e| RpcError::bug(&format!("the query program answered no answer: {e}")))?;
        if let (Some(columns), Some(rows)) = (answer.columns, answer.rows) {
            return reply(&Rows {
                database: &name,
                columns,
                rows,
                truncated: answer.truncated.unwrap_or(false),
            });
        }
        match answer.error.as_deref() {
            Some("replaced") => {}
            Some("not_a_read") => {
                return Err(veil(
                    Args::invalid("sql", "one statement that only reads").with_detail("not_a_read"),
                ));
            }
            Some("sql") => {
                let why = answer.message.as_deref().unwrap_or("SQLite refused it");
                let refused = Args::invalid("sql", why).with_detail("sql");
                return Err(veil(refused.with_message(why)));
            }
            Some(
                why @ ("timed_out" | "locked" | "needs_recovery" | "denied" | "not_a_database"),
            ) => return Err(veil(RpcError::database(why))),
            _ => return Err(RpcError::bug("the query program could not read the file")),
        }
    }
    Err(veil(RpcError::database("replaced")))
}

/// `params` of `arti_query`: at most `QueryParamsMax` strings, numbers,
/// and nulls, in the statement's order; none without it.
fn query_params(args: &Args<'_>) -> Result<Vec<serde_json::Value>> {
    let Some(raw) = args.raw("params") else {
        return Ok(Vec::new());
    };
    serde_json::from_str::<Vec<serde_json::Value>>(raw.get())
        .ok()
        .filter(|params| {
            params.len() <= as_usize::QUERY_PARAMS_MAX
                && params
                    .iter()
                    .all(|p| p.is_null() || p.is_string() || p.is_number())
        })
        .ok_or_else(|| {
            Args::invalid(
                "params",
                "a list of at most QueryParamsMax strings, numbers, and nulls",
            )
        })
}

/// Where the database `file` is now, for the host to open: its path, and
/// the (device, inode) that must be found there. The guest may query the
/// file at its Ref and nothing a link there leads to.
fn database_file(call: &Call<'_>, file: &Ref) -> Result<(String, (u64, u64))> {
    let (root, _) = open_source(call, file)?;
    let meta = root
        .stat(call.ctx, file.rel())
        .map_err(|e| fs_error(call, e, Some(file), Op::Query))?;
    if meta.kind != FsKind::File || meta.resolved != *file {
        return Err(RpcError::refused(Why::Link, None, Some(Op::Query)));
    }
    if !meta.downloaded {
        return Err(RpcError::not_downloaded(file));
    }
    let top = root
        .real_path()
        .map_err(|e| fs_error(call, e, Some(file), Op::Query))?;
    let top = String::from_utf8(top).map_err(|_| RpcError::invalid_ref())?;
    Ok((format!("{top}/{}", file.rel()), meta.identity))
}

/// The app a tool call names: a guest may name only its own.
fn named_app(call: &Call<'_>, args: &Args<'_>) -> Result<Ref> {
    let app = call.parse_ref(&args.required("app")?)?;
    if call.principal.kind == PrincipalKind::Guest
        && call.dispatcher.guest_app(call.principal).as_ref() != Some(&app)
    {
        return Err(RpcError::forbidden(Some(&app), None));
    }
    Ok(app)
}

/// The file a tool's `file` argument, `text`, names inside the folder
/// `app`: its rel there, and its Ref.
fn inside(app: &Ref, text: &str) -> Result<(Rel, Ref)> {
    let file = Rel::parse(text)
        .ok()
        .filter(|r| !r.is_root())
        .ok_or_else(RpcError::invalid_ref)?;
    let target = app.join_rel(&file).map_err(|_| RpcError::invalid_ref())?;
    Ok((file, target))
}

/// The target of a single-file tool: `{ app, folder, file }`,
/// `{ app, file }`, or `{ ref }` for `mcp`.
fn target(call: &Call<'_>, args: &Args<'_>) -> Result<Target> {
    match Within::of(call, args)? {
        Some(within) => within.target(&args.required("file")?),
        None if call.principal.kind == PrincipalKind::Mcp && args.has("ref") => {
            Ok(Target::Ref(call.parse_ref(&args.required("ref")?)?))
        }
        None => Err(Args::invalid("app", "required")),
    }
}

/// A file's content as a tool returns it.
#[derive(Serialize)]
struct Content {
    content: Box<RawValue>,
    encoding: &'static str,
    revision: String,
    state: &'static str,
    /// To the agent that proposed it alone: the content is its own
    /// proposal's, not the disk's (decision 50).
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<String>,
    /// With `proposal`: the disk is no longer as the proposal found it.
    #[serde(skip_serializing_if = "Option::is_none")]
    stale: Option<bool>,
}

/// Why a file's content cannot be returned, for `arti_read_many`.
fn reason(error: &RpcError) -> &'static str {
    error.reason.as_str()
}

fn raw_string(text: &str) -> Result<Box<RawValue>> {
    serde_json::value::to_raw_value(text)
        .map_err(|e| RpcError::bug(&format!("a string does not serialize: {e}")))
}

/// Reads `target` for a tool: the bytes and their revision, the JSON value
/// as its exact text (or the part `pointer` names), text as UTF-8, and
/// anything else as base64; `cap` bounds what is returned. `memo` is what
/// the caller's answer has learned of the apps and their schemas. The file
/// is read in `folder` when the caller holds open the folder that its
/// parent reached (`store::read_in`).
fn content(
    call: &Call<'_>,
    root: &Arc<Root>,
    folder: Option<&OpenDir>,
    target: &Ref,
    pointer: Option<&str>,
    cap: Limit,
    memo: &mut schema::Memo,
) -> Result<Content> {
    let max = if pointer.is_some() { limits::READ } else { cap };
    if let Some(at) = call.dispatcher.guest_past(call.principal) {
        let read = past::read(call, target, max, at)?;
        return shaped(call, root, target, read, pointer, cap, memo);
    }
    let allow = allow(call, Op::Read);
    let read = store::read_in(call.ctx, root, folder, target.rel(), max, &allow)
        .map_err(|e| store_error(call, e, target, Op::Read, None))?;
    shaped(call, root, target, read, pointer, cap, memo)
}

/// What a tool returns of a file in its form `target` names: from the
/// caller's own proposal for it, to the agent that made one, when the
/// call names a Ref (`spec/refs-and-storage.md` §10); else from the disk, as `content` reads
/// it.
fn content_of(
    call: &Call<'_>,
    root: &Arc<Root>,
    folder: Option<&OpenDir>,
    target: &Target,
    pointer: Option<&str>,
    cap: Limit,
    memo: &mut schema::Memo,
) -> Result<Content> {
    if let Target::Ref(asked) = target
        && let Some(mine) = propose::read_mine(call, asked)?
    {
        let read = store::Read {
            revision: Revision::of(&mine.bytes),
            bytes: mine.bytes,
            resolved: asked.clone(),
        };
        let mut content = shaped(call, root, asked, read, pointer, cap, memo)?;
        content.proposal = Some(mine.proposal.id);
        content.stale = Some(mine.stale);
        return Ok(content);
    }
    content(call, root, folder, target.target(), pointer, cap, memo)
}

/// `read`, the bytes of `target` and where it resolved, as a tool returns
/// them (`content`).
fn shaped(
    call: &Call<'_>,
    root: &Arc<Root>,
    target: &Ref,
    read: store::Read,
    pointer: Option<&str>,
    cap: Limit,
    memo: &mut schema::Memo,
) -> Result<Content> {
    let revision = read.revision.to_string();
    let too_large = |len: usize| {
        let actual = u64::try_from(len).unwrap_or(u64::MAX);
        (actual > cap.value).then(|| RpcError::too_large(cap, actual))
    };
    if target.rel().name().is_some_and(schema::is_json) {
        match schema::parse_json(&read.bytes) {
            Ok(value) => {
                let text = String::from_utf8_lossy(&read.bytes);
                let part = match pointer {
                    Some(pointer) => jsontext::pointer(&text, pointer).map_err(|e| match e {
                        PointerError::Invalid => Args::invalid("pointer", "not a JSON Pointer"),
                        PointerError::Missing => RpcError::not_found(target),
                    })?,
                    None => text.trim(),
                };
                if let Some(error) = too_large(part.len()) {
                    return Err(error);
                }
                // A request stopped while the file is judged answers that
                // it stopped: a schema the stop kept from being read does
                // not make the file `valid`.
                let conforms = memo
                    .conforms(call.ctx, root, &read.resolved, &value)
                    .map_err(RpcError::stopped)?;
                let state = if conforms { "valid" } else { "schema_mismatch" };
                return Ok(Content {
                    content: RawValue::from_string(part.to_owned())
                        .map_err(|_| call.internal("JSON text that parsed"))?,
                    encoding: "json",
                    revision,
                    state,
                    proposal: None,
                    stale: None,
                });
            }
            Err(Rejection::InvalidJson { offset }) if pointer.is_some() => {
                return Err(RpcError::invalid_json(offset));
            }
            Err(_) => {
                let (encoding, content) = plain(read.bytes)?;
                return Ok(Content {
                    content,
                    encoding,
                    revision,
                    state: "invalid_json",
                    proposal: None,
                    stale: None,
                });
            }
        }
    }
    if pointer.is_some() {
        return Err(Args::invalid("pointer", "only a JSON file has parts"));
    }
    let (encoding, content) = plain(read.bytes)?;
    Ok(Content {
        content,
        encoding,
        revision,
        state: "valid",
        proposal: None,
        stale: None,
    })
}

/// Bytes as a tool returns them when they are not JSON: UTF-8 text when
/// they are valid UTF-8, else base64.
fn plain(bytes: Vec<u8>) -> Result<(&'static str, Box<RawValue>)> {
    let (encoding, text) = encode(bytes, None);
    let encoding = match encoding {
        Encoding::Utf8 => "utf8",
        Encoding::Base64 => "base64",
    };
    Ok((encoding, raw_string(&text)?))
}

/// The most content one read returns to this caller.
fn read_cap(call: &Call<'_>) -> Limit {
    if call.principal.kind == PrincipalKind::Mcp {
        limits::MCP_READ
    } else {
        limits::READ
    }
}

#[derive(Serialize)]
struct ReadOut {
    #[serde(flatten)]
    named: Named,
    #[serde(flatten)]
    content: Content,
}

/// `arti_read`.
fn read(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    let target = target(call, args)?;
    let pointer = args.text("pointer")?;
    let content = check(call, Op::Read, target.target())
        .and_then(|()| {
            let (root, _) = open_source(call, target.target())?;
            downloading(call, root, target.target(), || {
                content_of(
                    call,
                    root,
                    None,
                    &target,
                    pointer.as_deref(),
                    read_cap(call),
                    &mut schema::Memo::default(),
                )
            })
        })
        .map_err(|error| target.veil(error))?;
    reply(&ReadOut {
        named: target.named(),
        content,
    })
}

#[derive(Serialize)]
#[serde(untagged)]
enum ManyItem {
    Read(ReadOut),
    Failed(Failed),
}

#[derive(Serialize)]
struct Failed {
    #[serde(flatten)]
    named: Named,
    error: &'static str,
    /// `gone`, for a file of the past that history no longer holds;
    /// `not_downloaded`, for one whose content is not on this machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<&'static str>,
}

#[derive(Serialize)]
struct Many {
    files: Vec<ManyItem>,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<String>,
}

/// `arti_read_many`: the files named, in order, or those a glob matches in
/// the app folder, sorted, each with its own revision or error, within one
/// byte budget; a cursor continues where it stopped. In the folder form
/// only named files: a bound folder is never walked.
fn read_many(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    let max_files = as_usize::READ_MANY_MAX_FILES;
    let mut truncated = false;
    let mut targets: Vec<Target> = Vec::new();
    match Within::of(call, args)? {
        Some(within @ Within::Bound { .. }) => {
            if args.has("glob") {
                return Err(RpcError::unsupported(
                    "a bound folder reads the files it is given; list it a folder at a time",
                ));
            }
            let rels = args
                .texts("files")?
                .ok_or_else(|| Args::invalid("files", "required"))?;
            for rel in rels {
                targets.push(within.target(&rel)?);
            }
        }
        Some(Within::App(app)) => {
            check(call, Op::Read, &app)?;
            let rels: Vec<String> = match (args.texts("files")?, args.text("glob")?) {
                (Some(files), None) => files,
                (None, Some(glob)) => {
                    let pattern =
                        Pattern::parse(&glob).map_err(|_| Args::invalid("glob", "a pattern"))?;
                    let (root, _) = open_source(call, &app)?;
                    let (found, cut) = matching(call, root, &app, &pattern)?;
                    truncated |= cut;
                    found
                }
                _ => return Err(Args::invalid("files", "files or glob")),
            };
            let within = Within::App(app);
            for rel in rels {
                targets.push(within.target(&rel)?);
            }
        }
        None if call.principal.kind == PrincipalKind::Mcp => {
            let refs = args
                .texts("refs")?
                .ok_or_else(|| Args::invalid("refs", "required"))?;
            for text in refs {
                targets.push(Target::Ref(call.parse_ref(&text)?));
            }
        }
        None => return Err(Args::invalid("app", "required")),
    }
    if targets.len() > max_files {
        targets.truncate(max_files);
        truncated = true;
    }
    let start: usize = match args.text("cursor")? {
        Some(cursor) => cursor
            .parse()
            .map_err(|_| Args::invalid("cursor", "a cursor this tool returned"))?,
        None => 0,
    };
    let budget = if call.principal.kind == PrincipalKind::Mcp {
        limits::MCP_READ
    } else {
        limits::READ_MANY
    };
    let mut used = 0u64;
    let mut files = Vec::new();
    let mut cursor = None;
    // One for the whole answer: an app's manifest is read and each of its
    // schemas compiled once, however many of its files are read.
    let mut memo = schema::Memo::default();
    // One folder held open at a time, each file read in it: a glob's files
    // come sorted, so a folder's files come together.
    let mut held: Option<Held> = None;
    // A guest of the past reads its files at once, the disk first, then
    // history once (`past::reads`); the reads stop where the disk's bytes
    // pass the budget, and a cursor takes the rest.
    let mut past = match call.dispatcher.guest_past(call.principal) {
        Some(at) => {
            let refs: Vec<Ref> = targets
                .iter()
                .skip(start)
                .map(|target| target.target().clone())
                .collect();
            Some(past::reads(call, &refs, budget, Some(budget.value), at)?.into_iter())
        }
        None => None,
    };
    for (index, target) in targets.iter().enumerate().skip(start) {
        let got = match &mut past {
            Some(reads) => {
                let Some(read) = reads.next() else {
                    truncated = true;
                    cursor = Some(index.to_string());
                    break;
                };
                check(call, Op::Read, target.target()).and_then(|()| {
                    let (root, _) = open_source(call, target.target())?;
                    shaped(call, root, target.target(), read?, None, budget, &mut memo)
                })
            }
            None => check(call, Op::Read, target.target()).and_then(|()| {
                let (root, _) = open_source(call, target.target())?;
                let folder = hold(call, root, &mut held, target.target());
                content_of(call, root, folder, target, None, budget, &mut memo)
            }),
        };
        match got {
            Ok(content) => {
                let size = u64::try_from(content.content.get().len()).unwrap_or(u64::MAX);
                if used.saturating_add(size) > budget.value {
                    truncated = true;
                    cursor = Some(index.to_string());
                    break;
                }
                used += size;
                files.push(ManyItem::Read(ReadOut {
                    named: target.named(),
                    content,
                }));
            }
            Err(error)
                if error.reason == crate::rpc::api::ErrorReason::Unavailable
                    && error
                        .detail()
                        .is_some_and(|d| d == "deadline" || d == "cancelled") =>
            {
                return Err(target.veil(error));
            }
            Err(error) => files.push(ManyItem::Failed(Failed {
                named: target.named(),
                error: reason(&error),
                detail: error
                    .detail()
                    .and_then(|said| ["gone", NOT_DOWNLOADED].into_iter().find(|d| *d == said)),
            })),
        }
    }
    reply(&Many {
        files,
        truncated,
        cursor,
    })
}

/// The folder an answer that reads many files holds open: the parent of
/// the files it reads, as their Refs name it, and the folder that reached,
/// when it could be opened.
struct Held {
    parent: Ref,
    folder: Option<OpenDir>,
}

/// The open folder that `target`'s parent reaches, to read `target` in it:
/// the one `held` when its parent is the same, else that parent, opened in
/// its place. None when it cannot be opened, and the file is read from the
/// root, which says why.
fn hold<'h>(
    call: &Call<'_>,
    root: &Root,
    held: &'h mut Option<Held>,
    target: &Ref,
) -> Option<&'h OpenDir> {
    let parent = Ref::new(target.source().clone(), target.rel().parent()?);
    if held.as_ref().is_none_or(|held| held.parent != parent) {
        let folder = root.open_dir(call.ctx, parent.rel()).ok();
        *held = Some(Held { parent, folder });
    }
    held.as_ref()?.folder.as_ref()
}

/// The listing of the folder at `rel` that a walk of `app`'s folder
/// reached, when there is one to read (`spec/capabilities.md` §2): the
/// app's own folder resolving where the caller may not list is
/// `forbidden`, as a link out of a bound folder is; a folder below it that
/// does is passed over, as an entry the grants leave out is, and so is one
/// that cannot be listed.
fn within_app(
    call: &Call<'_>,
    app: &Ref,
    rel: &Rel,
    listing: std::result::Result<Listing, Unlisted>,
) -> Result<Option<Listing>> {
    match listing {
        Ok(listing) => Ok(Some(listing)),
        Err(Unlisted::Failed(FsError::Stopped(stop))) => Err(RpcError::stopped(stop)),
        Err(Unlisted::Refused) if rel == app.rel() => Err(call.refused(app, Op::List)),
        Err(_) => Ok(None),
    }
}

/// The rels of the files in `app`'s folder that `pattern` matches, sorted,
/// never through a symlink and within a walk's bounds, and whether the
/// walk stopped before the end.
fn matching(
    call: &Call<'_>,
    root: &Root,
    app: &Ref,
    pattern: &Pattern,
) -> Result<(Vec<String>, bool)> {
    let mut found = Vec::new();
    let may_list = |r: &Ref| policy::check(call.capability, Op::List, r).is_ok();
    if let Some(at) = call.dispatcher.guest_past(call.principal) {
        let page = call.dispatcher.guest_entry(call.principal);
        let listed = |rel: &Rel, listing| within_app(call, app, rel, listing);
        let (_, path) = open_source(call, app)?;
        let walked = past::walk_disk(call, root, app, &may_list, &listed)?.at(
            call,
            root,
            path,
            at,
            &may_list,
            page.as_ref(),
        )?;
        for entry in walked.entries.iter().filter(|e| e.kind == EntryKind::File) {
            if let Some(rel) = entry.target.rel().below(app.rel())
                && pattern.matches(rel.as_str())
            {
                found.push(rel.to_string());
            }
        }
        found.sort();
        return Ok((found, walked.truncated));
    }
    let mut walk = root.walk(call.ctx, app.rel(), Bounds::scan(), &may_list);
    while let Some(reached) = walk.next() {
        let Some(listing) = within_app(call, app, &reached.rel, reached.listing)? else {
            continue;
        };
        let below = reached.rel.below(app.rel()).unwrap_or_else(Rel::root);
        for listed in listing.entries.iter().filter(|l| l.kind == EntryKind::File) {
            if let Ok(rel) = below.join(&listed.name)
                && pattern.matches(rel.as_str())
            {
                found.push(rel.to_string());
            }
        }
    }
    found.sort();
    Ok((found, walk.truncated()))
}

#[derive(Serialize)]
struct Saved {
    #[serde(flatten)]
    named: Named,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    /// A named agent's write kept as a proposal, waiting for the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<String>,
}

/// The bytes a save writes — a JSON value's exact text re-indented, a
/// UTF-8 string, or base64 bytes, exactly one — and that form, in which a
/// conflict answers.
fn payload(args: &Args<'_>) -> Result<(Vec<u8>, Form)> {
    let (text, form) = match (args.raw("data"), args.text("text")?, args.text("base64")?) {
        (Some(data), None, None) => (data.get().to_owned(), Form::Json),
        (None, Some(text), None) => (text, Form::Utf8),
        (None, None, Some(encoded)) => (encoded, Form::Base64),
        _ => {
            return Err(Args::invalid(
                "data",
                "exactly one of data, text, and base64",
            ));
        }
    };
    let bytes = form
        .bytes(&text)
        .ok_or_else(|| Args::invalid("base64", "not base64"))?;
    Ok((bytes, form))
}

/// The `data/` folder a create may fill in: the named app's, or the
/// innermost app's whose `data/` holds the target.
fn data_folder(call: &Call<'_>, root: &Root, target: &Target) -> Result<Option<Rel>> {
    if let Target::App { app, .. } = target {
        let data = app.join(DATA).map_err(|_| RpcError::invalid_ref())?;
        return Ok(Some(data.rel().clone()));
    }
    super::data_folder_of(call, root, target.target(), Op::Create)
}

/// Writes `content`, which came in `form`, to a target: a digest-guarded
/// replace with a base, a no-clobber create without one, which makes the
/// missing folders of the app's `data/` when `folders` says so. A named
/// agent that may only propose there proposes it, guarded as `guarded`
/// says.
fn write(
    call: &Call<'_>,
    target: &Target,
    (content, form): (&[u8], Form),
    base: Option<&Revision>,
    folders: bool,
    guarded: Guard,
) -> Result<Outcome> {
    match base {
        Some(base) => replace_or_propose(call, target.target(), content, form, base, guarded),
        None => create_or_propose(
            call,
            target.target(),
            content,
            |root| {
                if folders {
                    data_folder(call, root, target)
                } else {
                    Ok(None)
                }
            },
            guarded,
        ),
    }
}

/// What a write by a tool in `target`'s form is guarded by when it is
/// proposed: the caller's own proposal for a call that names a Ref, the
/// disk for a call in an app's form (`spec/refs-and-storage.md` §10).
fn guarded(target: &Target) -> Guard {
    match target {
        Target::Ref(_) => Guard::Overlay,
        Target::App { .. } | Target::Bound { .. } => Guard::Disk,
    }
}

/// `arti_save`: a file in `data/`, or in a folder the user let the app
/// write in.
fn save(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    let target = target(call, args)?;
    let base = args.base()?;
    if !target.may_be_written() {
        let op = if base.is_some() {
            Op::Write
        } else {
            Op::Create
        };
        return Err(RpcError::forbidden(Some(target.target()), Some(op)));
    }
    let (content, form) = payload(args)?;
    let done = write(
        call,
        &target,
        (&content, form),
        base.as_ref(),
        true,
        guarded(&target),
    )
    .map_err(|error| target.veil(error))?;
    reply(&Saved {
        named: target.named(),
        revision: done.revision(),
        proposal: done.proposal(),
    })
}

#[derive(Serialize)]
struct Deleted {
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    /// A named agent's delete kept as a proposal, waiting for the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<String>,
}

/// `arti_delete`: a file in `data/`, or in a folder the user let the app
/// write in, with the revision it replaces; its bytes stay in history.
fn delete(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    let target = target(call, args)?;
    if !target.may_be_written() {
        return Err(RpcError::forbidden(Some(target.target()), Some(Op::Delete)));
    }
    let base = args
        .base()?
        .ok_or_else(|| Args::invalid("baseRevision", "a revision"))?;
    let done = delete_or_propose(call, target.target(), &base, guarded(&target))
        .map_err(|error| target.veil(error))?;
    let named = target.named();
    reply(&Deleted {
        folder: named.folder,
        file: named.file,
        proposal: done.proposal(),
    })
}

#[derive(Serialize)]
struct Listed {
    file: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    modified: Option<String>,
}

#[derive(Serialize)]
struct ListOut {
    entries: Vec<Listed>,
    truncated: bool,
}

#[derive(Serialize)]
struct BoundList {
    folder: String,
    entries: Vec<Listed>,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<String>,
}

/// `arti_list` in the folder form: the entries of one folder inside a
/// bound folder — the bound folder itself without `dir` — sorted by name,
/// a page at a time, never through a symlink, each named by its rel below
/// the bound folder.
fn list_bound(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    let (name, folder) = bound(call, args)?;
    let below = match args.text("dir")? {
        Some(dir) if !dir.is_empty() => Rel::parse(&dir)
            .ok()
            .filter(|rel| !rel.is_root())
            .ok_or_else(RpcError::invalid_ref)?,
        _ => Rel::root(),
    };
    let after = args.text("cursor")?;
    let dir = folder
        .rel()
        .join_rel(&below)
        .map_err(|_| RpcError::invalid_ref())?;
    let target = Ref::new(folder.source().clone(), dir);
    let max = as_usize::SCAN_MAX_ENTRIES;
    if let Some(at) = call.dispatcher.guest_past(call.principal) {
        return past_list_bound(call, name, &below, &target, after.as_deref(), at);
    }
    let listing = check(call, Op::List, &target)
        .and_then(|()| {
            let (root, _) = open_source(call, &target)?;
            let listing = root
                .list(call.ctx, target.rel(), max)
                .map_err(|e| fs_error(call, e, Some(&target), Op::List))?;
            check(call, Op::List, &listing.resolved)?;
            Ok(listing)
        })
        .map_err(|error| error.veiled(&name))?;
    let page = as_usize::LIST_PAGE_MAX;
    let (entries, cursor) = paged(&listing.entries, after.as_deref(), page, |listed| {
        let kind = match listed.kind {
            _ if listed.symlink => return Ok(None),
            EntryKind::File => "file",
            EntryKind::Folder => "folder",
            EntryKind::Other | EntryKind::Forbidden => return Ok(None),
        };
        let Ok(rel) = below.join(&listed.name) else {
            return Ok(None);
        };
        Ok(Some(Listed {
            file: rel.to_string(),
            kind,
            size: (kind == "file").then_some(listed.size),
            modified: listed.modified.map(rfc3339),
        }))
    })?;
    // `truncated` says the folder holds more: another page, or more than
    // the listing took (`ScanMaxEntries`), which no cursor reaches.
    reply(&BoundList {
        folder: name,
        entries,
        truncated: cursor.is_some() || listing.truncated,
        cursor,
    })
}

/// `list_bound` for a guest of the past: the folder `target`, `below` the
/// bound folder `name`, as it was at `at` (`past::folder`), a page at a
/// time after the name `after`.
fn past_list_bound(
    call: &Call<'_>,
    name: String,
    below: &Rel,
    target: &Ref,
    after: Option<&str>,
    at: crate::history::At,
) -> Result<Box<RawValue>> {
    let may_list = |r: &Ref| policy::check(call.capability, Op::List, r).is_ok();
    let (entries, truncated) = check(call, Op::List, target)
        .and_then(|()| {
            let (root, path) = open_source(call, target)?;
            past::folder(call, root, path, target, at, &may_list)
        })
        .map_err(|error| error.veiled(&name))?;
    let page = as_usize::LIST_PAGE_MAX;
    let mut listed = Vec::new();
    let mut cursor = None;
    let mut last: Option<&str> = None;
    for entry in &entries {
        let Some(leaf) = entry.target.rel().name() else {
            continue;
        };
        if after.is_some_and(|after| leaf <= after) {
            continue;
        }
        let Ok(rel) = below.join(leaf) else {
            continue;
        };
        if listed.len() == page {
            cursor = last.map(str::to_owned);
            break;
        }
        last = Some(leaf);
        listed.push(Listed {
            file: rel.to_string(),
            kind: if entry.kind == EntryKind::File {
                "file"
            } else {
                "folder"
            },
            size: entry.size.filter(|_| entry.kind == EntryKind::File),
            modified: entry.modified.map(rfc3339),
        });
    }
    reply(&BoundList {
        folder: name,
        entries: listed,
        truncated: cursor.is_some() || truncated,
        cursor,
    })
}

/// `arti_list`: in the app form, what a glob matches in the app folder
/// (every file and folder without one); in the folder form, one folder of
/// a bound folder; for `mcp`, `{ ref, cursor? }` lists one folder as
/// `catalog.list` does.
fn list(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    if args.has("folder") {
        return list_bound(call, args);
    }
    if !args.has("app") && call.principal.kind == PrincipalKind::Mcp && args.has("ref") {
        let mut params = serde_json::Map::new();
        params.insert("ref".to_owned(), args.required("ref")?.into());
        if let Some(cursor) = args.text("cursor")? {
            params.insert("cursor".to_owned(), cursor.into());
        }
        let raw =
            serde_json::value::to_raw_value(&params).map_err(|_| call.internal("list params"))?;
        let target = call.parse_ref(&args.required("ref")?)?;
        check(call, Op::List, &target)?;
        return catalog_list(&Call {
            params: &raw,
            ..*call
        });
    }
    let app = named_app(call, args)?;
    check(call, Op::List, &app)?;
    let pattern = match args.text("glob")? {
        Some(glob) => Pattern::parse(&glob).map_err(|_| Args::invalid("glob", "a pattern"))?,
        None => Pattern::parse("**").map_err(|_| call.internal("**"))?,
    };
    let (root, path) = open_source(call, &app)?;
    let cap = as_usize::LIST_PAGE_MAX;
    let mut entries = Vec::new();
    let mut truncated = false;
    let may_list = |r: &Ref| policy::check(call.capability, Op::List, r).is_ok();
    if let Some(at) = call.dispatcher.guest_past(call.principal) {
        let page = call.dispatcher.guest_entry(call.principal);
        let listed = |rel: &Rel, listing| within_app(call, &app, rel, listing);
        let walked = past::walk_disk(call, root, &app, &may_list, &listed)?.at(
            call,
            root,
            path,
            at,
            &may_list,
            page.as_ref(),
        )?;
        for entry in &walked.entries {
            let Some(rel) = entry.target.rel().below(app.rel()) else {
                continue;
            };
            if !pattern.matches(rel.as_str()) {
                continue;
            }
            if entries.len() == cap {
                truncated = true;
                break;
            }
            let file = entry.kind == EntryKind::File;
            entries.push(Listed {
                file: rel.to_string(),
                kind: if file { "file" } else { "folder" },
                size: entry.size.filter(|_| file),
                modified: entry.modified.map(rfc3339),
            });
        }
        truncated |= walked.truncated;
        return reply(&ListOut { entries, truncated });
    }
    let mut walk = root.walk(call.ctx, app.rel(), Bounds::scan(), &may_list);
    'walk: while let Some(reached) = walk.next() {
        let Some(listing) = within_app(call, &app, &reached.rel, reached.listing)? else {
            continue;
        };
        let below = reached.rel.below(app.rel()).unwrap_or_else(Rel::root);
        for listed in &listing.entries {
            let kind = match listed.kind {
                EntryKind::File => "file",
                EntryKind::Folder => "folder",
                EntryKind::Other | EntryKind::Forbidden => continue,
            };
            let (Ok(rel), Ok(full)) = (below.join(&listed.name), reached.rel.join(&listed.name))
            else {
                continue;
            };
            if !pattern.matches(rel.as_str()) || !may_list(&Ref::new(app.source().clone(), full)) {
                continue;
            }
            if entries.len() == cap {
                truncated = true;
                break 'walk;
            }
            entries.push(Listed {
                file: rel.to_string(),
                kind,
                size: (kind == "file").then_some(listed.size),
                modified: listed.modified.map(rfc3339),
            });
        }
    }
    truncated |= walk.truncated();
    reply(&ListOut { entries, truncated })
}

#[derive(Serialize)]
struct Opened {
    #[serde(rename = "ref")]
    target: String,
}

/// `arti_open`: in the desktop host, the shell opens the Ref under that
/// artifact's own contract, so opening grants nothing; the result names
/// the Ref for the host. Other hosts cannot open anything.
fn open(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    if call.principal.kind != PrincipalKind::Guest {
        return Err(RpcError::unsupported(
            "only the desktop host opens artifacts",
        ));
    }
    if args.has("folder") {
        return open_bound(call, args);
    }
    let app = named_app(call, args)?;
    let target = match (args.text("file")?, args.text("ref")?) {
        (Some(file), None) => inside(&app, &file)?.1,
        (None, Some(text)) => call.parse_ref(&text)?,
        _ => return Err(Args::invalid("file", "file or ref")),
    };
    check(call, Op::Open, &target)?;
    reply(&Opened {
        target: target.to_string(),
    })
}

/// `arti_open` in the folder form: a file the binding reads, which the
/// host then opens for the user. The op checked is `read`, as the binding
/// grants it: it holds no `open`, so a guest naming a Ref in the app form
/// learns nothing of where its folder is. Only a file opens, and only one
/// whose resolved target the guest may read and that is no page: an HTML
/// file, by its name or its link's target, would run as a guest, and one
/// app starts no other without the user. The answer names the file by its
/// rel, and the shell learns its Ref from `guest.folder`.
fn open_bound(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    if args.has("ref") {
        return Err(Args::invalid("ref", "the folder form names a file"));
    }
    let target = target(call, args)?;
    let at = target.target();
    check(call, Op::Read, at)
        .and_then(|()| {
            let (root, _) = open_source(call, at)?;
            let meta = root
                .stat(call.ctx, at.rel())
                .map_err(|e| fs_error(call, e, Some(at), Op::Read))?;
            if meta.kind != FsKind::File {
                return Err(RpcError::unsupported(
                    "the folder form opens a file, not a folder",
                ));
            }
            check(call, Op::Read, &meta.resolved)?;
            if is_page(at) || is_page(&meta.resolved) {
                return Err(RpcError::unsupported(
                    "the folder form opens a document, never a page or an app",
                ));
            }
            Ok(())
        })
        .map_err(|error| target.veil(error))?;
    reply(&target.named())
}

/// `arti_log`: one diagnostic for the app, from its view in an MCP Apps
/// host or a guest's reporter; `read` on the app.
fn log(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    let app = named_app(call, args)?;
    check(call, Op::Read, &app)?;
    let (root, _) = open_source(call, &app)?;
    let folder = open_app(call, root, &app, Op::Read)?;
    let line = match args.raw("line") {
        Some(raw) => Some(
            serde_json::from_str::<u64>(raw.get())
                .map_err(|_| Args::invalid("line", "a line number"))?,
        ),
        None => None,
    };
    let entry = super::diagnostics::logged(
        call,
        &args.required("level")?,
        args.required("message")?,
        args.text("source")?,
        line,
    )?;
    let resolved = folder.resolved().clone();
    super::diagnostics::record(
        call,
        &resolved,
        &super::diagnostics::rate_key(call, &resolved),
        &entry,
    )?;
    reply(&serde_json::Map::new())
}

/// `arti_inspect` (`mcp`): `artifact.inspect`, and the artifact's `check`
/// issues — an app's entry scan and data files as well as its manifest —
/// read inside that folder alone.
fn inspect(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    if call.principal.kind != PrincipalKind::Mcp {
        return Err(RpcError::forbidden(None, Some(Op::Read)));
    }
    let target = call.parse_ref(&args.required("ref")?)?;
    let (root, _) = open_source(call, &target)?;
    let issues = match open_artifact(call, root, &target, Op::Read)? {
        Artifact::File(_) => Vec::new(),
        Artifact::Folder(folder) => report::issues_at(call.ctx, root, folder.resolved().rel())
            .map_err(|e| fs_error(call, e, Some(&target), Op::Read))?,
    };
    let params = serde_json::value::to_raw_value(&serde_json::json!({"ref": target.to_string()}))
        .map_err(|_| call.internal("inspect params"))?;
    let inspected = artifact_inspect(&Call {
        params: &params,
        ..*call
    })?;
    let mut out: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(inspected.get()).map_err(|_| call.internal("inspect result"))?;
    out.insert(
        "issues".to_owned(),
        serde_json::to_value(issues).map_err(|_| call.internal("issues"))?,
    );
    reply(&out)
}

/// `arti_check` (`mcp`): the `check` report of the folder at `ref` and of
/// each folder below it that is an app or has a manifest, named by the Ref
/// and read inside that folder alone (`spec/cli.md` §2).
fn check_report(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    if call.principal.kind != PrincipalKind::Mcp {
        return Err(RpcError::forbidden(None, Some(Op::Read)));
    }
    let target = call.parse_ref(&args.required("ref")?)?;
    let (root, _) = open_source(call, &target)?;
    match open_artifact(call, root, &target, Op::Read)? {
        Artifact::File(_) => Err(RpcError::unsupported("arti_check checks a folder")),
        Artifact::Folder(folder) => {
            let checked =
                report::check_folder(call.ctx, root, folder.resolved().rel(), target.to_string())
                    .map_err(|e| fs_error(call, e, Some(&target), Op::Read))?;
            reply(&checked)
        }
    }
}

#[derive(Serialize)]
struct Updated {
    #[serde(rename = "ref")]
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    /// A named agent's change kept as a proposal, waiting for the user;
    /// the app is unchanged, so no issues are given.
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issues: Option<Vec<crate::rpc::api::Issue>>,
}

/// `arti_update_app` (`mcp` only): one file of an app outside `data/` —
/// the entry by default — replaced with a base or created without one; a
/// manifest must be valid. The result carries the app's `check` issues.
fn update_app(call: &Call<'_>, args: &Args<'_>) -> Result<Box<RawValue>> {
    if call.principal.kind != PrincipalKind::Mcp {
        return Err(RpcError::forbidden(None, Some(Op::Write)));
    }
    let app = call.parse_ref(&args.required("app")?)?;
    let (root, _) = open_source(call, &app)?;
    let folder = match open_app(call, root, &app, Op::Read) {
        Ok(folder) => folder,
        Err(error) if error.reason == crate::rpc::api::ErrorReason::Forbidden => {
            return Err(RpcError::forbidden(Some(&app), Some(Op::Write)));
        }
        Err(error) => return Err(error),
    };
    let resolved = folder.resolved().clone();
    let file = match args.text("file")? {
        Some(file) => file,
        None => folder
            .entry
            .clone()
            .unwrap_or_else(|| folder.manifest().entry())
            .to_string(),
    };
    let (file, target_ref) = inside(&resolved, &file)?;
    let base = args.base()?;
    let op = if base.is_some() {
        Op::Write
    } else {
        Op::Create
    };
    if in_data(&file) {
        return Err(RpcError::forbidden(Some(&target_ref), Some(op)));
    }
    let (text, form) = match (args.text("text")?, args.text("base64")?) {
        (Some(text), None) => (text, Form::Utf8),
        (None, Some(encoded)) => (encoded, Form::Base64),
        _ => return Err(Args::invalid("text", "exactly one of text and base64")),
    };
    let content = form
        .bytes(&text)
        .ok_or_else(|| Args::invalid("base64", "not base64"))?;
    let target = Target::App {
        app: resolved.clone(),
        file,
        target: target_ref,
    };
    let done = write(
        call,
        &target,
        (&content, form),
        base.as_ref(),
        false,
        Guard::Overlay,
    )?;
    if let Outcome::Proposed(proposal) = &done {
        return reply(&Updated {
            target: target.target().to_string(),
            revision: None,
            proposal: Some(proposal.id.clone()),
            issues: None,
        });
    }
    // The file is written, so the request's context no longer stops the
    // answer: a stop here would say that nothing was written, and its
    // caller, asking again, would meet `conflict` with its own content.
    // What is left reads the app's entry and its `data/`, at most
    // `DataMaxFiles` files, as the request does when nothing stops it.
    let finishing = call.ctx.finishing();
    let call = &Call {
        ctx: &finishing,
        ..*call
    };
    let issues = issues_of(call, root, &resolved)?;
    reply(&Updated {
        target: target.target().to_string(),
        revision: done.revision(),
        proposal: None,
        issues: Some(issues),
    })
}
