//! The agent's tools over stdio (`spec/mcp.md` §3): what the model
//! sees, what each tool answers under the grants, and that nothing the
//! user has not shown reaches it.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_core::rpc::McpGrants;
use artidir_mcp::Options;
use common::{as_shell, call, connect, dispatcher, workspace};
use serde_json::{Value, json};

/// The notes folder shown, and the tasks app shown and editable.
fn notes_and_tasks() -> Options {
    Options {
        grants: McpGrants {
            read: vec!["main:notes".into()],
            apps: vec!["main:apps/tasks".into()],
            edit: vec!["main:apps/tasks".into()],
            ..McpGrants::default()
        },
        model_writes: false,
        from_settings: false,
        agent: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_tool_is_listed_with_truthful_hints_and_who_sees_it() {
    let s = workspace();
    let client = connect(dispatcher(&s), notes_and_tasks(), true).await;
    let tools: Vec<Value> = client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| serde_json::to_value(t).unwrap())
        .collect();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "app_main_tasks",
            "arti_sources",
            "arti_list",
            "arti_search",
            "arti_inspect",
            "arti_read",
            "arti_read_many",
            "arti_check",
            "arti_save",
            "arti_delete",
            "arti_contract",
            "arti_diagnostics",
            "arti_log",
        ],
        "in the order of spec/mcp.md §3; an edit grant lists save and delete"
    );
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        let writes = matches!(name, "arti_save" | "arti_delete" | "arti_log");
        let replaces = matches!(name, "arti_save" | "arti_delete");
        assert_eq!(tool["annotations"]["readOnlyHint"], !writes, "{name}");
        assert_eq!(tool["annotations"]["destructiveHint"], replaces, "{name}");
        assert_eq!(
            tool["annotations"]["idempotentHint"],
            name != "arti_log",
            "{name}: a replay of a save or delete is refused"
        );
        assert_eq!(tool["annotations"]["openWorldHint"], false, "{name}");
        let visibility = &tool["_meta"]["ui"]["visibility"];
        let wanted = match name {
            "app_main_tasks" | "arti_list" | "arti_read" | "arti_read_many" => {
                json!(["model", "app"])
            }
            "arti_save" | "arti_delete" | "arti_log" => json!(["app"]),
            _ => json!(["model"]),
        };
        assert_eq!(visibility, &wanted, "{name}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sources_say_what_each_shown_ref_allows() {
    let s = workspace();
    let client = connect(dispatcher(&s), notes_and_tasks(), true).await;
    let sources = call(&client, "arti_sources", json!({})).await;
    assert_eq!(sources["isError"], false, "{sources}");
    let out = &sources["structuredContent"];
    assert_eq!(out["sources"].as_array().unwrap().len(), 1);
    assert_eq!(out["sources"][0]["id"], "main");
    assert_eq!(
        out["access"],
        json!([
            {"ref": "main:notes"},
            {"ref": "main:apps/tasks", "visible": true, "edit": true}
        ])
    );
    assert_eq!(
        sources["content"][0]["text"],
        "artidir: 1 sources, 2 Refs shown"
    );
    client.cancel().await.unwrap();

    let everything = Options {
        grants: McpGrants {
            read_all: true,
            edit_everywhere: true,
            ..McpGrants::default()
        },
        model_writes: false,
        from_settings: false,
        agent: None,
    };
    let client = connect(dispatcher(&s), everything, false).await;
    let sources = call(&client, "arti_sources", json!({})).await;
    assert_eq!(
        sources["structuredContent"]["access"],
        json!([{"ref": "main:.", "edit": true}])
    );
    client.cancel().await.unwrap();

    let client = connect(dispatcher(&s), Options::default(), true).await;
    let sources = call(&client, "arti_sources", json!({})).await;
    assert_eq!(
        sources["structuredContent"],
        json!({"sources": [], "access": []}),
        "without grants there is nowhere to look"
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn listing_searching_and_reading_reach_only_what_was_shown() {
    let s = workspace();
    s.file("ws/notes/plan.md", "# Plan\nsecret words too\n");
    let client = connect(dispatcher(&s), notes_and_tasks(), true).await;

    let listed = call(&client, "arti_list", json!({"ref": "main:notes"})).await;
    let refs: Vec<&str> = listed["structuredContent"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, ["main:notes/plan.md", "main:notes/secret.md"]);
    assert!(
        listed["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("main:notes: ")
    );
    let refused = call(&client, "arti_list", json!({"ref": "main:apps"})).await;
    assert_eq!(refused["structuredContent"]["reason"], "forbidden");
    let view = call(
        &client,
        "arti_list",
        json!({"app": "main:apps/tasks", "glob": "data/*"}),
    )
    .await;
    assert_eq!(
        view["structuredContent"]["entries"][0]["file"],
        "data/board.json"
    );

    let found = call(
        &client,
        "arti_search",
        json!({"query": "secret", "content": true}),
    )
    .await;
    let results = found["structuredContent"]["results"].as_array().unwrap();
    assert!(!results.is_empty(), "{found}");
    assert!(
        results
            .iter()
            .all(|r| r["ref"].as_str().unwrap().starts_with("main:notes/")),
        "only readable Refs: {found}"
    );
    assert_eq!(
        found["content"][0]["text"],
        format!("search \"secret\": {} results", results.len())
    );

    let many = call(
        &client,
        "arti_read_many",
        json!({"refs": ["main:notes/plan.md", "main:apps/hidden/app.html", "main:apps/tasks/data/board.json"]}),
    )
    .await;
    let files = many["structuredContent"]["files"].as_array().unwrap();
    assert_eq!(files[0]["content"], "# Plan\nsecret words too\n");
    assert!(files[0]["revision"].is_string());
    assert_eq!(
        files[1]["error"], "forbidden",
        "one file it may not read fails alone"
    );
    assert_eq!(files[2]["content"], json!({"n": 0}));
    assert_eq!(
        many["content"][0]["text"]
            .as_str()
            .unwrap()
            .split(": ")
            .next(),
        Some("main:notes/plan.md and 2 more")
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn inspect_and_check_say_what_is_wrong_with_an_app() {
    let s = workspace();
    s.file(
        "ws/apps/tasks/app.html",
        "<!doctype html><script>indexedDB.open('x')</script>",
    );
    let client = connect(dispatcher(&s), notes_and_tasks(), true).await;
    let inspected = call(&client, "arti_inspect", json!({"ref": "main:apps/tasks"})).await;
    let out = &inspected["structuredContent"];
    assert_eq!(out["kind"], "app");
    assert_eq!(out["contract"]["entry"], "main:apps/tasks/app.html");
    assert_eq!(out["issues"][0]["code"], "uses_web_storage");
    assert!(
        inspected["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("main:apps/tasks: "),
        "the manifest's text is data, and the mirror says whose"
    );
    let checked = call(&client, "arti_check", json!({"ref": "main:apps/tasks"})).await;
    let report = &checked["structuredContent"];
    assert_eq!(report["reportVersion"], 1);
    assert_eq!(report["results"][0]["root"], "main:apps/tasks");
    assert_eq!(report["summary"]["warnings"], 1);
    assert!(
        !checked
            .to_string()
            .contains(&s.0.to_string_lossy().into_owned()),
        "no native path"
    );
    let refused = call(&client, "arti_check", json!({"ref": "main:apps/hidden"})).await;
    assert_eq!(refused["structuredContent"]["reason"], "forbidden");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_contract_needs_no_grant_and_diagnostics_need_the_app() {
    let s = workspace();
    let d = dispatcher(&s);
    let client = connect(d.clone(), Options::default(), true).await;
    let contract = call(&client, "arti_contract", json!({})).await;
    assert_eq!(contract["isError"], false, "{contract}");
    assert_eq!(contract["structuredContent"]["apiVersion"], 1);
    assert!(contract["structuredContent"]["guide"].is_string());
    let refused = call(
        &client,
        "arti_diagnostics",
        json!({"app": "main:apps/tasks"}),
    )
    .await;
    assert_eq!(refused["structuredContent"]["reason"], "forbidden");
    client.cancel().await.unwrap();

    let client = connect(d.clone(), notes_and_tasks(), true).await;
    let logged = call(
        &client,
        "arti_log",
        json!({"app": "main:apps/tasks", "level": "error", "message": "cards is undefined"}),
    )
    .await;
    assert_eq!(logged["isError"], false, "{logged}");
    let reports = call(
        &client,
        "arti_diagnostics",
        json!({"app": "main:apps/tasks", "limit": 5}),
    )
    .await;
    assert_eq!(
        reports["structuredContent"]["entries"][0]["message"],
        "cards is undefined"
    );
    assert_eq!(reports["content"][0]["text"], "main:apps/tasks: 1 reports");
    let shell = as_shell(&d, "diagnostics.list", json!({"ref": "main:apps/tasks"}));
    assert_eq!(shell["entries"], reports["structuredContent"]["entries"]);
    client.cancel().await.unwrap();
}
