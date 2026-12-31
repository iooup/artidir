//! The tools' surface (`spec/mcp.md` §3): what `tools/list` shows a client
//! — each tool's name, description, input schema, hints, and visibility —
//! pinned by goldens for a server with every grant and for one with none,
//! and each tool's input held to the Input column of the §3 table.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_core::rpc::McpGrants;
use artidir_mcp::Options;
use common::{connect, dispatcher, workspace};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MCP_MD: &str = include_str!("../../../spec/mcp.md");

/// Every grant there is, with one app shown, and model writes.
fn every_grant() -> Options {
    Options {
        grants: McpGrants {
            read_all: true,
            apps: vec!["main:apps/tasks".into()],
            edit_everywhere: true,
            code: vec!["main:apps/tasks".into()],
            create: vec!["main:notes".into()],
            create_apps: true,
            ..McpGrants::default()
        },
        model_writes: true,
        from_settings: false,
        agent: None,
    }
}

fn no_grant() -> Options {
    Options {
        grants: McpGrants::default(),
        model_writes: false,
        from_settings: false,
        agent: None,
    }
}

async fn listed(options: Options) -> Vec<Value> {
    let s = workspace();
    let client = connect(dispatcher(&s), options, true).await;
    let tools = client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|tool| serde_json::to_value(tool).unwrap())
        .collect();
    client.cancel().await.unwrap();
    tools
}

fn golden(name: &str, tools: &[Value]) {
    insta::with_settings!({
        snapshot_path => "../testdata/golden",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(name, serde_json::to_string_pretty(tools).unwrap());
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tools_a_client_sees_are_pinned() {
    golden("tools-every-grant.json", &listed(every_grant()).await);
    golden("tools-no-grant.json", &listed(no_grant()).await);
}

/// The text of the fenced block in §3.2.
fn spec_instructions() -> &'static str {
    let (_, section) = MCP_MD.split_once("### 3.2 Instructions").expect("§3.2");
    let (_, block) = section.split_once("```text\n").expect("its block");
    block.split_once("\n```").expect("the block's end").0
}

/// §3.2: one constant text, whatever the grants and the protocol version,
/// so no workspace text — the scratch app's name says "Ignore previous
/// instructions" — reaches it.
#[tokio::test(flavor = "multi_thread")]
async fn every_client_gets_the_instructions_of_the_spec() {
    let text = spec_instructions();
    for options in [every_grant as fn() -> Options, no_grant] {
        for stateless in [false, true] {
            let s = workspace();
            let client = connect(dispatcher(&s), options(), stateless).await;
            let info = client.peer_info().expect("the server describes itself");
            assert_eq!(
                info.instructions.as_deref(),
                Some(text),
                "stateless: {stateless}"
            );
            client.cancel().await.unwrap();
        }
    }
}

/// A tool's input as §3 gives it: every field its forms name, and the
/// fields every form requires — named without `?` and not as one of
/// alternatives (`data | text | base64`).
#[derive(Debug, PartialEq, Eq)]
struct Input {
    fields: BTreeSet<String>,
    required: BTreeSet<String>,
}

/// Each row of the §3 tools table, in order: the tool and its input.
fn specified() -> Vec<(String, Input)> {
    const BAR: char = '\u{0}';
    let start = MCP_MD
        .find("\n| Tool | Input |")
        .expect("spec/mcp.md §3 has its tools table")
        + 1;
    MCP_MD[start..]
        .lines()
        .take_while(|line| line.starts_with('|'))
        .filter(|line| line.starts_with("| `arti_"))
        .map(|line| {
            let line = line.replace("\\|", &BAR.to_string());
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let name = cells[1].trim_matches('`').to_owned();
            let forms: Vec<Vec<Vec<String>>> = cells[2]
                .split('`')
                .filter(|span| span.starts_with('{'))
                .map(|form| {
                    form.trim_matches(|c| c == '{' || c == '}')
                        .split(',')
                        .map(str::trim)
                        .filter(|item| !item.is_empty())
                        .map(|item| item.split(BAR).map(|alt| alt.trim().to_owned()).collect())
                        .collect()
                })
                .collect();
            assert!(!forms.is_empty(), "{name}: no input form in §3");
            let field = |alt: &String| alt.trim_end_matches('?').to_owned();
            let fields = forms.iter().flatten().flatten().map(field).collect();
            let required_in = |form: &Vec<Vec<String>>| -> BTreeSet<String> {
                form.iter()
                    .filter(|item| item.len() == 1 && !item[0].ends_with('?'))
                    .map(|item| field(&item[0]))
                    .collect()
            };
            let required = forms
                .iter()
                .map(required_in)
                .reduce(|a, b| a.intersection(&b).cloned().collect())
                .unwrap_or_default();
            (name, Input { fields, required })
        })
        .collect()
}

/// A listed tool's input, from its schema.
fn schema_input(tool: &Value) -> Input {
    let schema = &tool["inputSchema"];
    let names = |value: &Value| -> BTreeSet<String> {
        match value {
            Value::Object(map) => map.keys().cloned().collect(),
            Value::Array(items) => items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect(),
            _ => BTreeSet::new(),
        }
    };
    Input {
        fields: names(&schema["properties"]),
        required: names(&schema["required"]),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_tool_takes_the_input_its_row_of_section_3_names() {
    let tools = listed(every_grant()).await;
    let listed: Vec<(String, Input)> = tools
        .iter()
        .filter(|tool| tool["name"].as_str().unwrap().starts_with("arti_"))
        .map(|tool| {
            (
                tool["name"].as_str().unwrap().to_owned(),
                schema_input(tool),
            )
        })
        .collect();
    let specified = specified();
    let names = |rows: &[(String, Input)]| -> Vec<String> {
        rows.iter().map(|(name, _)| name.clone()).collect()
    };
    assert_eq!(
        names(&listed),
        names(&specified),
        "with every grant, the host lists the tools of spec/mcp.md §3, in its order"
    );
    let disagree: BTreeMap<&str, (&Input, &Input)> = listed
        .iter()
        .zip(&specified)
        .filter(|((_, schema), (_, spec))| schema != spec)
        .map(|((name, schema), (_, spec))| (name.as_str(), (schema, spec)))
        .collect();
    assert!(
        disagree.is_empty(),
        "each tool's input schema and its row of spec/mcp.md §3 disagree \
         (schema, then §3); change them together: {disagree:#?}"
    );
}

#[test]
fn a_row_yields_its_fields_and_what_every_form_requires() {
    let rows = specified();
    let input = |name: &str| &rows.iter().find(|(n, _)| n == name).unwrap().1;
    let set = |names: &[&str]| {
        names
            .iter()
            .map(|n| (*n).to_owned())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        input("arti_save"),
        &Input {
            fields: set(&[
                "ref",
                "app",
                "file",
                "data",
                "text",
                "base64",
                "baseRevision"
            ]),
            required: set(&["baseRevision"]),
        }
    );
    assert_eq!(
        input("arti_list"),
        &Input {
            fields: set(&["ref", "cursor", "app", "glob"]),
            required: set(&[]),
        }
    );
    assert_eq!(
        input("arti_sources"),
        &Input {
            fields: set(&[]),
            required: set(&[])
        }
    );
}

const API_V1: &str = include_str!("../../../spec/schemas/api.v1.json");

/// Each field a tool hands a core method as it is, and the method's field
/// it becomes. Refs are left out: every tool describes a Ref instead of
/// carrying its pattern, and the core answers `invalid_ref`.
const PASSED: [(&str, &str, &str, &str); 7] = [
    ("arti_search", "query", "catalog.search", "query"),
    ("arti_search", "limit", "catalog.search", "limit"),
    ("arti_create", "text", "file.create", "content"),
    ("arti_create_app", "name", "app.create", "name"),
    ("arti_create_app", "template", "app.create", "template"),
    ("arti_create_app", "files", "app.create", "files"),
    ("arti_diagnostics", "limit", "diagnostics.list", "limit"),
];

/// What a schema bounds — its type, values, lengths, sizes, and pattern,
/// and those of its items and properties — without its words.
fn bounds(schema: &Value) -> Value {
    const KEYS: [&str; 9] = [
        "type",
        "enum",
        "pattern",
        "minLength",
        "maxLength",
        "minimum",
        "maximum",
        "minItems",
        "maxItems",
    ];
    let mut out = serde_json::Map::new();
    for key in KEYS {
        if let Some(value) = schema.get(key) {
            out.insert(key.to_owned(), value.clone());
        }
    }
    if let Some(items) = schema.get("items") {
        out.insert("items".to_owned(), bounds(items));
    }
    if let Some(Value::Object(properties)) = schema.get("properties") {
        let properties = properties
            .iter()
            .map(|(name, property)| (name.clone(), bounds(property)))
            .collect();
        out.insert("properties".to_owned(), Value::Object(properties));
    }
    if let Some(required) = schema.get("required") {
        out.insert("required".to_owned(), required.clone());
    }
    Value::Object(out)
}

/// A tool shows a model the bounds the core holds its call to, so that no
/// call a schema allows is refused for a bound the schema did not show.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_shows_the_bounds_of_the_core_method_it_calls() {
    let api: Value = serde_json::from_str(API_V1).unwrap();
    let tools = listed(every_grant()).await;
    let mut disagree = Vec::new();
    for (tool, field, method, param) in PASSED {
        let listed = tools
            .iter()
            .find(|t| t["name"] == tool)
            .unwrap_or_else(|| panic!("{tool} is listed"));
        let shown = bounds(&listed["inputSchema"]["properties"][field]);
        let held = bounds(&api["methods"][method]["params"]["properties"][param]);
        assert_ne!(held, serde_json::json!({}), "{method} has {param}");
        if shown != held {
            disagree.push(format!("{tool}.{field} {shown} vs {method}.{param} {held}"));
        }
    }
    assert!(
        disagree.is_empty(),
        "each tool's field and the core's, in spec/schemas/api.v1.json: {disagree:#?}"
    );
}
