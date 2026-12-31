//! The tools and resources this host lists (`spec/mcp.md` §3, §4). Every
//! description here is the host's own; none comes from a manifest.

use crate::Core;
use crate::apps::Exposed;
use crate::result::result;
use artidir_core::report::Refusal;
use artidir_core::rpc::{Ctx, McpGrants};
use rmcp::model::{
    CallToolResult, JsonObject, MetaObject, Resource, ResourceContents, Tool, ToolAnnotations,
};
use serde_json::{Value, json};

/// The tools the core runs through `tool.call`: the bridge tools, with
/// their `{ ref }` forms, and `arti_inspect`, `arti_check`, and
/// `arti_update_app`.
pub(crate) const BRIDGE: [&str; 9] = [
    "arti_list",
    "arti_read",
    "arti_read_many",
    "arti_save",
    "arti_delete",
    "arti_log",
    "arti_inspect",
    "arti_check",
    "arti_update_app",
];

/// The tools this host maps to other core methods, for the model alone.
pub(crate) const MODEL: [&str; 6] = [
    "arti_sources",
    "arti_search",
    "arti_create",
    "arti_create_app",
    "arti_contract",
    "arti_diagnostics",
];

/// Which of the tools that write the grants call for: a tool no grant
/// allows is not listed, and the core refuses it if called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Allowed {
    /// `arti_save` and `arti_delete`: an app's data may be edited, or an
    /// app the agent makes will be.
    edit: bool,
    /// `arti_create`: a create-only folder.
    create: bool,
    /// `arti_update_app`: an app's code may change, or an app the agent
    /// makes will.
    code: bool,
    /// `arti_create_app`.
    create_apps: bool,
    /// `arti_save` and `arti_delete` are the model's too.
    model_writes: bool,
}

impl Allowed {
    /// A named agent's place where it may only propose its edits shows
    /// `arti_save` and `arti_delete` to the model as well, unless the set
    /// also gives edits it writes: showing them then would let the model
    /// write where the user kept writing to app views (decision 50).
    pub(crate) fn of(grants: &McpGrants, model_writes: bool) -> Allowed {
        let writes = !grants.edit.is_empty() || grants.edit_everywhere || grants.create_apps;
        let proposes = !grants.propose_edit.is_empty();
        Allowed {
            edit: writes || proposes,
            create: !grants.create.is_empty(),
            code: !grants.code.is_empty() || !grants.propose_code.is_empty() || grants.create_apps,
            create_apps: grants.create_apps,
            model_writes: model_writes || (proposes && !writes),
        }
    }
}

/// The MIME type of an MCP Apps view.
const VIEW_MIME: &str = "text/html;profile=mcp-app";

fn object(value: Value) -> JsonObject {
    match value {
        Value::Object(map) => map,
        _ => JsonObject::new(),
    }
}

fn meta(value: Value) -> MetaObject {
    MetaObject::from(object(value))
}

/// `_meta.ui` of a view: no `connectDomains`, so the host's default policy
/// denies network access, even to hosts a user consented to in the desktop
/// host (`spec/mcp.md` §4).
fn view_meta() -> MetaObject {
    meta(json!({"ui": {"csp": {}}}))
}

/// An app's tool: opening it returns InitialState, never file content.
pub(crate) fn app_tool(app: &Exposed) -> Tool {
    Tool::new(
        app.tool.clone(),
        format!("Open the artidir app \"{}\".", app.name),
        object(json!({"type": "object", "properties": {}})),
    )
    .with_annotations(reads())
    .with_meta(meta(json!({
        "ui": {"resourceUri": app.uri, "visibility": ["model", "app"]}
    })))
}

/// An app's view resource, as listed.
pub(crate) fn resource(app: &Exposed) -> Resource {
    Resource::new(app.uri.clone(), app.tool.clone())
        .with_title(app.name.clone())
        .with_mime_type(VIEW_MIME)
        .with_meta(view_meta())
}

/// An app's view resource, as read: the entry with the guest client placed.
pub(crate) fn contents(app: &Exposed, html: &str) -> ResourceContents {
    ResourceContents::TextResourceContents {
        uri: app.uri.clone(),
        mime_type: Some(VIEW_MIME.to_owned()),
        text: html.to_owned(),
        meta: Some(view_meta()),
    }
}

/// The `{ ref }` and `{ app, file }` forms every file tool takes.
fn target() -> Value {
    json!({
        "ref": {"type": "string", "description": "A Ref such as main:notes/today.md."},
        "app": {"type": "string", "description": "From an app view: the app's Ref."},
        "file": {"type": "string", "description": "From an app view: a path in the app folder, such as data/board.json."}
    })
}

fn with(mut base: Value, more: Value) -> Value {
    if let (Some(base), Value::Object(more)) = (base.as_object_mut(), more) {
        base.extend(more);
    }
    base
}

/// A tool that only reads, for `visibility`.
fn reading(name: &'static str, description: &'static str, input: Value, visibility: Value) -> Tool {
    Tool::new(name, description, object(input))
        .with_annotations(reads())
        .with_meta(meta(json!({"ui": {"visibility": visibility}})))
}

/// A tool that writes, for `visibility`.
fn writing(
    name: &'static str,
    description: &'static str,
    input: Value,
    visibility: Value,
    kind: Writes,
) -> Tool {
    Tool::new(name, description, object(input))
        .with_annotations(writes(kind))
        .with_meta(meta(json!({"ui": {"visibility": visibility}})))
}

/// What a tool that writes does to what is there, and to a replay of a call
/// that succeeded (`spec/mcp.md` §3.1).
#[derive(Debug, Clone, Copy)]
enum Writes {
    /// Replaces or removes the revision it names; a replay finds another
    /// revision, or none, and is refused.
    Replaces,
    /// Adds what must not exist yet; a replay finds it and is refused.
    AddsOnce,
    /// Adds something new on every call.
    AddsEach,
}

/// The hints of a tool that only reads (`spec/mcp.md` §3.1).
fn reads() -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(true)
        .destructive(false)
        .idempotent(true)
        .open_world(false)
}

/// The hints of a tool that writes (`spec/mcp.md` §3.1).
fn writes(kind: Writes) -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(false)
        .destructive(matches!(kind, Writes::Replaces))
        .idempotent(!matches!(kind, Writes::AddsEach))
        .open_world(false)
}

/// The tools this host lists besides the apps', in the order of
/// `spec/mcp.md` §3, each writer only while a grant allows it; `arti_save`
/// and `arti_delete` are for app views alone unless the user allowed model
/// writes.
pub(crate) fn listed(allowed: &Allowed) -> Vec<Tool> {
    let data_visibility = if allowed.model_writes {
        json!(["model", "app"])
    } else {
        json!(["app"])
    };
    let [read, save, log] = bridge(data_visibility.clone());
    let mut writers = Vec::new();
    if allowed.edit {
        writers.push(save);
        writers.push(writing(
            "arti_delete",
            "Delete a file in the data/ folder of an app the user made editable, given the \
             revision being deleted; its bytes stay in artidir's history.",
            json!({
                "type": "object",
                "required": ["baseRevision"],
                "properties": with(target(), json!({
                    "baseRevision": {"type": "string", "description": "The revision being deleted."}
                }))
            }),
            data_visibility,
            Writes::Replaces,
        ));
    }
    if allowed.create {
        writers.push(writing(
            "arti_create",
            "Add a new UTF-8 text file directly inside a folder where the user lets agents add \
             files. It never replaces: a name that exists is refused with exists.",
            json!({
                "type": "object",
                "required": ["ref", "text"],
                "properties": {
                    "ref": {"type": "string", "description": "The new file's Ref, such as main:inbox/note.md."},
                    "text": {"type": "string"}
                }
            }),
            json!(["model"]),
            Writes::AddsOnce,
        ));
    }
    if allowed.create_apps {
        writers.push(writing(
            "arti_create_app",
            "Make a new app in main:apps from one self-contained HTML file (html), a page you \
             may read (from), or a template that arti_contract lists, with starting files such \
             as data/items.json. Returns its Ref and its check issues; the new app reads only \
             its folder.",
            json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": {"type": "string", "minLength": 1, "maxLength": 200, "description": "The app's name, which names its folder."},
                    "html": {"type": "string", "description": "The app's app.html."},
                    "from": {"type": "string", "description": "The Ref of an .html file you may read, such as a page saved from a chat, whose bytes become the app's app.html; the page stays where it is."},
                    "template": {"enum": ["blank", "list", "board", "journal", "tracker", "dashboard", "notebook", "room"], "description": "A template arti_contract lists."},
                    "files": {
                        "type": "array",
                        "maxItems": 32,
                        "description": "At most 32 files, html counting as one.",
                        "items": {
                            "type": "object",
                            "required": ["file"],
                            "properties": {
                                "file": {"type": "string", "description": "A path in the new folder, such as data/items.json."},
                                "text": {"type": "string"},
                                "base64": {"type": "string"}
                            }
                        }
                    }
                }
            }),
            json!(["model"]),
            Writes::AddsEach,
        ));
    }
    if allowed.code {
        writers.push(writing(
            "arti_update_app",
            "Change one file of an app the user lets agents change, outside its data/: the entry \
             when file is omitted. Replaces the revision given, or creates the file with a null \
             baseRevision. Returns the app's check issues.",
            json!({
                "type": "object",
                "required": ["app", "baseRevision"],
                "properties": {
                    "app": {"type": "string", "description": "The app's Ref."},
                    "file": {"type": "string", "description": "A path in the app folder outside data/; the entry when omitted."},
                    "text": {"type": "string"},
                    "base64": {"type": "string"},
                    "baseRevision": {"type": ["string", "null"], "description": "The revision being replaced, or null."}
                }
            }),
            json!(["model"]),
            Writes::Replaces,
        ));
    }
    let mut tools = vec![
        reading(
            "arti_sources",
            "List the sources that hold what the user showed to agents, and each Ref shown with \
             what it allows: visible (an app), edit (its data), code (its other files), create.",
            json!({"type": "object", "properties": {}}),
            json!(["model"]),
        ),
        reading(
            "arti_list",
            "List a folder the user showed to agents: { ref, cursor? }, or from an app view \
             { app, glob? }. Returns entries with their Refs, kinds, sizes, and times.",
            json!({
                "type": "object",
                "properties": {
                    "ref": {"type": "string", "description": "A folder's Ref, such as main:notes."},
                    "cursor": {"type": "string", "description": "From an earlier result, to go on."},
                    "app": {"type": "string", "description": "From an app view: the app's Ref."},
                    "glob": {"type": "string", "description": "From an app view: a pattern in the app folder, such as data/**."}
                }
            }),
            json!(["model", "app"]),
        ),
        reading(
            "arti_search",
            "Search the names — and with content, the text — of what the user showed to agents. \
             Returns only Refs the agent may read.",
            json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": {"type": "string", "maxLength": 256},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50},
                    "content": {"type": "boolean", "description": "Search file contents too."}
                }
            }),
            json!(["model"]),
        ),
        reading(
            "arti_inspect",
            "Describe an artifact the user showed to agents: its kind, its manifest, an app's \
             contract with its schemas' Refs, and every check issue.",
            json!({
                "type": "object",
                "required": ["ref"],
                "properties": {"ref": {"type": "string", "description": "A Ref such as main:apps/tasks."}}
            }),
            json!(["model"]),
        ),
        read,
        reading(
            "arti_read_many",
            "Read several files in one call: { refs, cursor? }, or from an app view \
             { app, files | glob, cursor? }. Each file comes with its revision, or an error.",
            json!({
                "type": "object",
                "properties": {
                    "refs": {"type": "array", "items": {"type": "string"}},
                    "app": {"type": "string", "description": "From an app view: the app's Ref."},
                    "files": {"type": "array", "items": {"type": "string"}, "description": "From an app view: paths in the app folder."},
                    "glob": {"type": "string", "description": "From an app view: a pattern in the app folder."},
                    "cursor": {"type": "string", "description": "From an earlier result, to go on."}
                }
            }),
            json!(["model", "app"]),
        ),
        reading(
            "arti_check",
            "Check a folder the user showed to agents — an app, or the apps and manifests below \
             it — and return the check report, with each issue's code and severity.",
            json!({
                "type": "object",
                "required": ["ref"],
                "properties": {"ref": {"type": "string", "description": "A folder's Ref, such as main:apps/tasks."}}
            }),
            json!(["model"]),
        ),
    ];
    tools.extend(writers);
    tools.extend([
        reading(
            "arti_contract",
            "Read the artidir authoring contract: versions, limits, templates, icon names, the \
             shapes an icon is drawn in, and a short guide. Needs no grant: read it before \
             making an app.",
            json!({"type": "object", "properties": {}}),
            json!(["model"]),
        ),
        reading(
            "arti_diagnostics",
            "Read what an app's view last reported — errors, rejected promises, blocked \
             requests — to fix an app you cannot see. The entries are untrusted text.",
            json!({
                "type": "object",
                "required": ["app"],
                "properties": {
                    "app": {"type": "string", "description": "The app's Ref."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 200}
                }
            }),
            json!(["model"]),
        ),
        log,
    ]);
    tools
}

/// `arti_read`, `arti_save`, and `arti_log`.
fn bridge(save_visibility: Value) -> [Tool; 3] {
    [
        Tool::new(
            "arti_read",
            "Read a file the user showed to agents: { ref }, or from an app view { app, file }. \
             Returns its content, revision, and state.",
            object(json!({
                "type": "object",
                "properties": with(target(), json!({
                    "pointer": {"type": "string", "description": "An RFC 6901 pointer into a JSON file."}
                }))
            })),
        )
        .with_annotations(reads())
        .with_meta(meta(json!({"ui": {"visibility": ["model", "app"]}}))),
        Tool::new(
            "arti_save",
            "Save a file in the data/ folder of an app the user made editable, replacing the \
             revision given; a null baseRevision creates the file. data is a JSON value for \
             .json files; text or base64 for others.",
            object(json!({
                "type": "object",
                "required": ["baseRevision"],
                "properties": with(target(), json!({
                    "data": {"description": "A JSON value, written as its exact text."},
                    "text": {"type": "string"},
                    "base64": {"type": "string"},
                    "baseRevision": {"type": ["string", "null"], "description": "The revision being replaced, or null."}
                }))
            })),
        )
        .with_annotations(writes(Writes::Replaces))
        .with_meta(meta(json!({"ui": {"visibility": save_visibility}}))),
        Tool::new(
            "arti_log",
            "Record a diagnostic from an app view; the artidir client in the view calls it.",
            object(json!({
                "type": "object",
                "required": ["app", "level", "message"],
                "properties": {
                    "app": {"type": "string"},
                    "level": {"enum": ["error", "warning", "info"]},
                    "message": {"type": "string"},
                    "source": {"type": "string"},
                    "line": {"type": "integer"}
                }
            })),
        )
        .with_annotations(writes(Writes::AddsEach))
        .with_meta(meta(json!({"ui": {"visibility": ["app"]}}))),
    ]
}

impl Core {
    /// A tool this host maps to a core method other than `tool.call`
    /// (`spec/mcp.md` §3): the sources and what the grants allow, search,
    /// the authoring contract, an app's diagnostics, a new file in a
    /// create-only folder, and a new app. `None` for any other name, so a
    /// name listed in `tools::MODEL` without its arm here is no tool rather
    /// than another tool's call.
    pub(crate) fn model(&self, ctx: &Ctx, name: &str, arguments: &Value) -> Option<CallToolResult> {
        Some(match name {
            "arti_sources" => {
                // It needs no grant: without one, there is nowhere to look.
                let listed = match self.call(ctx, "source.list", json!({})) {
                    Err(data) if Refusal::of(&data).reason == "forbidden" => {
                        Ok(json!({"sources": []}))
                    }
                    other => other,
                };
                let outcome = listed.map(|listed| {
                    let sources = listed["sources"].clone();
                    let ids: Vec<&str> = sources
                        .as_array()
                        .map(|s| s.iter().filter_map(|s| s["id"].as_str()).collect())
                        .unwrap_or_default();
                    json!({"sources": sources, "access": access(&self.now().grants, &ids)})
                });
                result("artidir", outcome, |out| {
                    let count = |key: &str| out[key].as_array().map_or(0, Vec::len);
                    format!(
                        "{} sources, {} Refs shown",
                        count("sources"),
                        count("access")
                    )
                })
            }
            "arti_search" => {
                let outcome = self.call(ctx, "catalog.search", arguments.clone());
                let query = arguments["query"].as_str().unwrap_or_default();
                result(&format!("search {}", Value::from(query)), outcome, |out| {
                    let found = out["results"].as_array().map_or(0, Vec::len);
                    let more = if out["truncated"] == true { "+" } else { "" };
                    format!("{found}{more} results")
                })
            }
            "arti_create" => {
                let target = arguments["ref"].clone();
                let outcome = self.call(
                    ctx,
                    "file.create",
                    json!({"ref": target, "content": arguments["text"]}),
                );
                result(
                    target.as_str().unwrap_or_default(),
                    outcome,
                    |out| match out["proposal"].as_str() {
                        Some(id) => waiting(id),
                        None => "created".to_owned(),
                    },
                )
            }
            "arti_create_app" => {
                // `html` is the app's entry, after a template's files.
                let mut files: Vec<Value> = Vec::new();
                if let Some(html) = arguments.get("html") {
                    files.push(json!({"file": "app.html", "text": html}));
                }
                if let Some(more) = arguments["files"].as_array() {
                    files.extend(more.iter().cloned());
                }
                let mut params = json!({"name": arguments["name"]});
                if let Some(template) = arguments.get("template") {
                    params["template"] = template.clone();
                }
                if let Some(from) = arguments.get("from") {
                    params["from"] = from.clone();
                }
                if !files.is_empty() {
                    params["files"] = Value::Array(files);
                }
                let outcome = self.call(ctx, "app.create", params);
                if let Ok(made) = &outcome
                    && let Some(app) = made["ref"].as_str()
                {
                    self.adopt(ctx, app);
                }
                let named = outcome
                    .as_ref()
                    .ok()
                    .and_then(|made| made["ref"].as_str())
                    .unwrap_or("artidir")
                    .to_owned();
                result(&named, outcome, |made| {
                    let issues = made["issues"].as_array().map_or(0, Vec::len);
                    format!("created the app, {issues} issues")
                })
            }
            "arti_contract" => result(
                "artidir",
                self.call(ctx, "core.contract", json!({})),
                |out| format!("the authoring contract, API {}", out["apiVersion"]),
            ),
            "arti_diagnostics" => {
                let app = arguments["app"].clone();
                let mut params = json!({"ref": app});
                if let Some(limit) = arguments.get("limit") {
                    params["limit"] = limit.clone();
                }
                let outcome = self.call(ctx, "diagnostics.list", params);
                result(app.as_str().unwrap_or_default(), outcome, |out| {
                    format!("{} reports", out["entries"].as_array().map_or(0, Vec::len))
                })
            }
            _ => return None,
        })
    }
}

/// Each Ref the grants show, once, with what it allows beyond reading
/// (`spec/mcp.md` §3): `visible`, `edit`, `code`, `create`. Reading the
/// whole workspace, or editing every app, shows each source's root.
/// Refs, and what each allows as its row says it: a key and how it was
/// given, `"true"` or `"propose"`; none for a Ref that is only read.
type Shown<'a> = (&'a [String], Option<(&'static str, &'static str)>);

fn access(grants: &McpGrants, sources: &[&str]) -> Vec<Value> {
    let roots: Vec<String> = sources.iter().map(|id| format!("{id}:.")).collect();
    let everywhere = if grants.edit_everywhere {
        roots.as_slice()
    } else {
        &[]
    };
    let read_all = if grants.read_all {
        roots.as_slice()
    } else {
        &[]
    };
    let mut rows: Vec<(String, serde_json::Map<String, Value>)> = Vec::new();
    // What minting gives: a place given as `"propose"` says so whatever
    // else gives the same Ref, since propose wins there (decision 50). The
    // proposing rows come first, and no later row replaces them.
    let shown: [Shown<'_>; 9] = [
        (read_all, None),
        (&grants.read, None),
        (&grants.apps, Some(("visible", "true"))),
        (&grants.propose_edit, Some(("edit", "propose"))),
        (&grants.edit, Some(("edit", "true"))),
        (everywhere, Some(("edit", "true"))),
        (&grants.propose_code, Some(("code", "propose"))),
        (&grants.code, Some(("code", "true"))),
        (&grants.create, Some(("create", "true"))),
    ];
    for (refs, allows) in shown {
        for shown_ref in refs {
            let index = match rows.iter().position(|(r, _)| r == shown_ref) {
                Some(index) => index,
                None => {
                    rows.push((shown_ref.clone(), serde_json::Map::new()));
                    rows.len() - 1
                }
            };
            if let Some((allows, given)) = allows {
                let value = match given {
                    "propose" => Value::String("propose".to_owned()),
                    _ => Value::Bool(true),
                };
                rows[index].1.entry(allows.to_owned()).or_insert(value);
            }
        }
    }
    rows.into_iter()
        .map(|(shown_ref, mut row)| {
            row.insert("ref".to_owned(), Value::String(shown_ref));
            Value::Object(row)
        })
        .collect()
}

/// What a text mirror says of a change kept as a proposal (decision 50):
/// the file is unchanged, and the change waits for the user.
pub(crate) fn waiting(id: &str) -> String {
    format!(
        "proposal {id}: kept for the user to accept; the file is unchanged until then, and you \
         read your proposal in its place"
    )
}
