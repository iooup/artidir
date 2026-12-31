//! The example apps a workspace is seeded with, served as MCP Apps views
//! (`examples/README.md`): `apps/tasks/app.html` is the view a manual trial
//! opens in Claude Desktop and the ext-apps basic-host. Over an in-memory
//! duplex stream, each example's tool opens it, its resource carries the
//! injected client and asks for no network, and the tasks board reads and
//! saves through the tools the view itself calls, held to its schema. An
//! agent in a chat writes an issue of Morning Paper with the model's own
//! tools, as the paper's README asks.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_core::rpc::McpGrants;
use artidir_mcp::Options;
use common::{Scratch, call, connect, dispatcher};
use rmcp::model::ReadResourceRequestParams;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const APPS: [&str; 7] = [
    "tasks",
    "budget",
    "morning-paper",
    "before-renewal",
    "trade-cards",
    "track-notes",
    "artivaults",
];

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

/// Copies the folder `from`, and everything in it, to `to`.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

/// A workspace holding the examples' apps, each visible to agents and the
/// tasks editable, as Settings › Agents would show them.
fn workspace() -> (Scratch, Options) {
    let s = Scratch::new();
    copy(&examples().join("apps"), &s.0.join("ws/apps"));
    let options = Options {
        grants: McpGrants {
            apps: APPS.iter().map(|a| format!("main:apps/{a}")).collect(),
            edit: vec!["main:apps/tasks".into()],
            ..McpGrants::default()
        },
        model_writes: false,
        from_settings: false,
        agent: None,
    };
    (s, options)
}

#[tokio::test(flavor = "multi_thread")]
async fn each_example_opens_as_a_view_with_the_client_and_no_network() {
    for stateless in [false, true] {
        let (s, options) = workspace();
        let client = connect(dispatcher(&s), options, stateless).await;
        for app in APPS {
            let tool = format!("app_main_{}", app.replace('-', "_"));
            let opened = call(&client, &tool, json!({})).await;
            assert_eq!(
                opened["structuredContent"]["app"],
                format!("main:apps/{app}")
            );
            assert!(
                !opened.to_string().contains("Renew the passport"),
                "InitialState carries no content"
            );
            let uri = format!("ui://artidir/main/apps/{app}/app.html");
            let read = client
                .read_resource(ReadResourceRequestParams::new(uri.as_str()))
                .await
                .unwrap();
            let read = serde_json::to_value(read).unwrap();
            let view = &read["contents"][0];
            assert_eq!(view["mimeType"], "text/html;profile=mcp-app", "{app}");
            assert_eq!(view["_meta"]["ui"]["csp"], json!({}), "{app}: no network");
            let html = view["text"].as_str().unwrap();
            assert!(html.contains("\"host\":\"mcp\""), "{app}: the client");
            let shipped =
                std::fs::read_to_string(examples().join(format!("apps/{app}/app.html"))).unwrap();
            assert!(
                html.ends_with(&shipped["<!doctype html>".len()..]),
                "{app}: the app's own bytes follow the client"
            );
        }
        let issues = call(
            &client,
            "arti_read_many",
            json!({"app": "main:apps/morning-paper", "glob": "data/issues/*.json"}),
        )
        .await;
        assert_eq!(
            issues["structuredContent"]["files"]
                .as_array()
                .unwrap()
                .len(),
            3,
            "{issues}"
        );
        client.cancel().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tasks_board_reads_and_saves_through_the_view_s_tools_and_keeps_its_shape() {
    let (s, options) = workspace();
    let client = connect(dispatcher(&s), options, true).await;
    let board = json!({"app": "main:apps/tasks", "file": "data/board.json"});
    let read = call(&client, "arti_read", board.clone()).await;
    let content = read["structuredContent"]["content"].clone();
    assert_eq!(content["tasks"][0]["title"], "Renew the passport");

    let mut next = content.clone();
    next["tasks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "chat", "title": "Added in a chat", "column": "next"}));
    let mut save = board.clone();
    save["data"] = next;
    save["baseRevision"] = read["structuredContent"]["revision"].clone();
    let saved = call(&client, "arti_save", save).await;
    assert_eq!(saved["isError"], false, "{saved}");
    let on_disk: Value = serde_json::from_str(&s.text("ws/apps/tasks/data/board.json")).unwrap();
    let tasks = on_disk["tasks"].as_array().unwrap();
    assert_eq!(tasks.last().unwrap()["title"], "Added in a chat");
    assert_eq!(tasks.len(), 7, "nothing else lost");

    let mut malformed = board.clone();
    malformed["data"] = json!({"version": 1, "tasks": []});
    malformed["baseRevision"] = saved["structuredContent"]["revision"].clone();
    let refused = call(&client, "arti_save", malformed).await;
    assert_eq!(refused["isError"], true);
    assert_eq!(refused["structuredContent"]["reason"], "schema_violation");
    // A client that shows only text learns where the data broke the
    // schema, and how (spec/mcp.md §3).
    let found = &refused["structuredContent"];
    assert_eq!(
        refused["content"][0]["text"],
        format!(
            "main:apps/tasks data/board.json: schema_violation (keyword={}, pointer={})",
            found["keyword"], found["pointer"]
        ),
        "{refused}"
    );

    let decisions = call(
        &client,
        "arti_save",
        json!({"app": "main:apps/before-renewal", "file": "data/decisions.json", "data": {"version": 1, "items": {}}, "baseRevision": null}),
    )
    .await;
    assert_eq!(
        decisions["structuredContent"]["reason"], "forbidden",
        "an app shown but not editable is read-only for agents"
    );
    client.cancel().await.unwrap();
}

/// The next issue goes out as the paper's README says: the settings read, the
/// issue created once, and `data/status.json` last, on the revision it read. A
/// save on an older one is a conflict that brings what is there now, a tone the
/// issue's schema does not know is refused, and the rest of the workspace stays
/// closed.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_writes_the_next_issue_of_morning_paper() {
    let s = Scratch::new();
    copy(&examples().join("apps"), &s.0.join("ws/apps"));
    let options = Options {
        grants: McpGrants {
            apps: vec!["main:apps/morning-paper".into()],
            edit: vec!["main:apps/morning-paper".into()],
            ..McpGrants::default()
        },
        model_writes: true,
        from_settings: false,
        agent: None,
    };
    let client = connect(dispatcher(&s), options, true).await;
    let read = async |file: &str| {
        let file = format!("main:apps/morning-paper/data/{file}");
        call(&client, "arti_read", json!({"ref": file})).await["structuredContent"].clone()
    };
    let settings = read("settings.json").await;
    assert_eq!(settings["content"]["topics"][0]["name"], "City");
    let status = read("status.json").await;
    assert_eq!(status["content"]["latest"], "2026-10-08");

    let next = "main:apps/morning-paper/data/issues/2026-10-09.json";
    let mut issue = json!({
        "version": 1, "date": "2026-10-09", "number": 13, "title": "The Morning Paper",
        "publishedAt": "2026-10-09T06:30:00+03:00", "by": "A test agent", "readMinutes": 1,
        "pulse": [{"label": "Harbour tram", "value": "Normal", "tone": "calm"}],
        "lead": {"id": "first-night", "section": "City", "headline": "The first night tram leaves",
                 "deck": "", "body": ["It was full."]},
        "sections": []
    });
    let publish = json!({"ref": next, "data": issue, "baseRevision": null});
    let refused = call(&client, "arti_save", publish).await;
    assert_eq!(
        refused["structuredContent"]["reason"], "schema_violation",
        "{refused}"
    );
    issue["pulse"][0]["tone"] = json!("flat");
    let publish = json!({"ref": next, "data": issue, "baseRevision": null});
    let out = call(&client, "arti_save", publish.clone()).await;
    assert_eq!(out["isError"], false, "{out}");
    let again = call(&client, "arti_save", publish).await;
    assert_eq!(again["isError"], true, "an issue goes out once: {again}");

    let mut told = status["content"].clone();
    told["latest"] = json!("2026-10-09");
    told["issueNumber"] = json!(13);
    told["unread"] = json!(["2026-10-08", "2026-10-09"]);
    told["count"] = json!(2);
    told["line"] = json!("Issue 13 · 2 unread");
    let tell = json!({"ref": "main:apps/morning-paper/data/status.json", "data": told, "baseRevision": status["revision"]});
    let last = call(&client, "arti_save", tell.clone()).await;
    assert_eq!(last["isError"], false, "{last}");
    let stale = call(&client, "arti_save", tell).await;
    assert_eq!(stale["structuredContent"]["reason"], "conflict", "{stale}");
    assert_eq!(
        stale["structuredContent"]["current"]["content"]["issueNumber"],
        13
    );
    let on_disk: Value =
        serde_json::from_str(&s.text("ws/apps/morning-paper/data/issues/2026-10-09.json")).unwrap();
    assert_eq!(on_disk["lead"]["headline"], "The first night tram leaves");

    // The paper is all this agent may change.
    let other = call(
        &client,
        "arti_read",
        json!({"ref": "main:apps/budget/data/budget.json"}),
    )
    .await;
    assert_eq!(other["structuredContent"]["reason"], "forbidden");
    client.cancel().await.unwrap();
}
