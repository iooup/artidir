//! Grants from the desktop app's Agents settings, and the tools that write
//! (`spec/mcp.md` §2–3): `agents.json` is read again when it changes,
//! so a change applies to the next call; each writing tool is listed only
//! while a grant allows it; an app an agent makes joins its grants at once.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_core::rpc::McpGrants;
use artidir_mcp::Options;
use common::{Client, Scratch, call, connect, dispatcher, workspace};
use serde_json::{Value, json};

fn from_settings() -> Options {
    Options {
        from_settings: true,
        ..Options::default()
    }
}

fn agents(s: &Scratch, value: &Value) {
    s.file(
        "state/agents.json",
        &serde_json::to_string_pretty(value).unwrap(),
    );
}

async fn names(client: &Client) -> Vec<String> {
    client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| t.name.to_string())
        .collect()
}

async fn tool(client: &Client, name: &str) -> Value {
    let tools = client.list_all_tools().await.unwrap();
    serde_json::to_value(tools.iter().find(|t| t.name == name).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_settings_grant_what_they_show_and_a_change_applies_to_the_next_call() {
    let s = workspace();
    let client = connect(dispatcher(&s), from_settings(), true).await;
    let secret = json!({"ref": "main:notes/secret.md"});
    let read = call(&client, "arti_read", secret.clone()).await;
    assert_eq!(
        read["structuredContent"]["reason"], "forbidden",
        "without the file nothing is readable"
    );

    agents(
        &s,
        &json!({"version": 1, "folders": [{"ref": "main:notes"}]}),
    );
    let read = call(&client, "arti_read", secret.clone()).await;
    assert_eq!(
        read["structuredContent"]["content"], "secret words",
        "{read}"
    );
    let sources = call(&client, "arti_sources", json!({})).await;
    assert_eq!(
        sources["structuredContent"]["access"],
        json!([{"ref": "main:notes"}])
    );

    agents(&s, &json!({"version": 1}));
    let read = call(&client, "arti_read", secret).await;
    assert_eq!(
        read["structuredContent"]["reason"], "forbidden",
        "hidden again, without a restart"
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_writing_tool_is_listed_only_while_a_grant_allows_it() {
    let s = workspace();
    let client = connect(dispatcher(&s), from_settings(), true).await;
    let writers = [
        "arti_save",
        "arti_delete",
        "arti_create",
        "arti_create_app",
        "arti_update_app",
    ];
    let listed = names(&client).await;
    assert!(
        writers.iter().all(|w| !listed.iter().any(|n| n == w)),
        "{listed:?}"
    );

    agents(
        &s,
        &json!({"version": 1, "apps": [{"ref": "main:apps/tasks", "visible": true, "edit": true}]}),
    );
    let listed = names(&client).await;
    assert!(listed.contains(&"app_main_tasks".to_owned()), "{listed:?}");
    for writer in ["arti_save", "arti_delete"] {
        assert!(listed.contains(&writer.to_owned()), "{writer}");
        assert_eq!(
            tool(&client, writer).await["_meta"]["ui"]["visibility"],
            json!(["app"])
        );
    }
    assert!(!listed.contains(&"arti_update_app".to_owned()));

    agents(
        &s,
        &json!({"version": 1, "modelWrites": true, "createApps": true,
                "folders": [{"ref": "main:notes", "create": true}]}),
    );
    let listed = names(&client).await;
    for writer in writers {
        assert!(listed.contains(&writer.to_owned()), "{writer}: {listed:?}");
    }
    assert_eq!(
        tool(&client, "arti_delete").await["_meta"]["ui"]["visibility"],
        json!(["model", "app"]),
        "model writes"
    );
    let delete = tool(&client, "arti_delete").await;
    assert_eq!(delete["annotations"]["readOnlyHint"], false);
    assert_eq!(delete["annotations"]["destructiveHint"], true);
    assert_eq!(
        tool(&client, "arti_create").await["annotations"]["destructiveHint"],
        false,
        "it never replaces"
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_deletes_data_adds_files_and_changes_code_only_where_shown() {
    let s = workspace();
    agents(
        &s,
        &json!({"version": 1, "modelWrites": true,
                "folders": [{"ref": "main:notes", "create": true}],
                "apps": [{"ref": "main:apps/tasks", "visible": true, "edit": true, "code": true}]}),
    );
    let client = connect(dispatcher(&s), from_settings(), true).await;

    let board = json!({"ref": "main:apps/tasks/data/board.json"});
    let read = call(&client, "arti_read", board.clone()).await;
    let mut delete = board.clone();
    delete["baseRevision"] = read["structuredContent"]["revision"].clone();
    let deleted = call(&client, "arti_delete", delete).await;
    assert_eq!(deleted["isError"], false, "{deleted}");
    assert!(!s.0.join("ws/apps/tasks/data/board.json").exists());

    let created = call(
        &client,
        "arti_create",
        json!({"ref": "main:notes/idea.md", "text": "# Idea\n"}),
    )
    .await;
    assert_eq!(
        created["structuredContent"]["ref"], "main:notes/idea.md",
        "{created}"
    );
    assert_eq!(s.text("ws/notes/idea.md"), "# Idea\n");
    let again = call(
        &client,
        "arti_create",
        json!({"ref": "main:notes/idea.md", "text": "other"}),
    )
    .await;
    assert_eq!(again["structuredContent"]["reason"], "exists");
    assert_eq!(
        again["content"][0]["text"],
        "main:notes/idea.md: exists. The file exists. Read its revision with arti_read, then replace it with that revision as baseRevision.",
        "the step artidir names, in the words of the tools"
    );
    assert_eq!(s.text("ws/notes/idea.md"), "# Idea\n", "never replaced");
    let deeper = call(
        &client,
        "arti_create",
        json!({"ref": "main:notes/deeper/idea.md", "text": "x"}),
    )
    .await;
    assert_eq!(deeper["structuredContent"]["reason"], "forbidden");

    let entry = call(
        &client,
        "arti_read",
        json!({"ref": "main:apps/tasks/app.html"}),
    )
    .await;
    let updated = call(
        &client,
        "arti_update_app",
        json!({"app": "main:apps/tasks", "text": "<!doctype html><p>v2</p>",
               "baseRevision": entry["structuredContent"]["revision"]}),
    )
    .await;
    assert_eq!(updated["isError"], false, "{updated}");
    assert!(updated["structuredContent"]["issues"].is_array());
    assert_eq!(s.text("ws/apps/tasks/app.html"), "<!doctype html><p>v2</p>");
    let outside = call(
        &client,
        "arti_update_app",
        json!({"app": "main:apps/web", "text": "<p>", "baseRevision": null}),
    )
    .await;
    assert_eq!(outside["structuredContent"]["reason"], "forbidden");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_app_joins_the_grants_at_once_and_is_recorded_only_in_settings_it_came_from() {
    let s = workspace();
    agents(&s, &json!({"version": 1, "createApps": true}));
    let client = connect(dispatcher(&s), from_settings(), true).await;
    let made = call(
        &client,
        "arti_create_app",
        json!({"name": "Habits", "html": "<!doctype html><p>habits</p>",
               "files": [{"file": "data/days.json", "text": "[]"}]}),
    )
    .await;
    assert_eq!(made["isError"], false, "{made}");
    let app = made["structuredContent"]["ref"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(app, "main:apps/habits");
    assert!(
        made["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("main:apps/habits: created the app")
    );
    let days = call(
        &client,
        "arti_read",
        json!({"app": app, "file": "data/days.json"}),
    )
    .await;
    assert_eq!(
        days["structuredContent"]["content"],
        json!([]),
        "readable at once"
    );
    assert!(
        names(&client).await.contains(&"app_main_habits".to_owned()),
        "and shown"
    );
    let recorded: Value = serde_json::from_str(&s.text("state/agents.json")).unwrap();
    assert_eq!(
        recorded["apps"],
        json!([{"ref": "main:apps/habits", "visible": true, "edit": true, "code": true}])
    );
    assert_eq!(recorded["createApps"], true, "the rest stays");
    let sources = call(&client, "arti_sources", json!({})).await;
    assert_eq!(
        sources["structuredContent"]["access"],
        json!([{"ref": "main:apps/habits", "visible": true, "edit": true, "code": true}])
    );
    client.cancel().await.unwrap();

    // From flags, it stays in this process's grants.
    let s = workspace();
    let flags = Options {
        grants: McpGrants {
            create_apps: true,
            ..McpGrants::default()
        },
        ..Options::default()
    };
    let client = connect(dispatcher(&s), flags, true).await;
    let made = call(
        &client,
        "arti_create_app",
        json!({"name": "Habits", "html": "<p>"}),
    )
    .await;
    assert_eq!(made["isError"], false, "{made}");
    assert!(names(&client).await.contains(&"app_main_habits".to_owned()));
    assert!(
        !s.0.join("state/agents.json").exists(),
        "never widens another client's grants"
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_flag_leaves_the_settings_file_alone() {
    let s = workspace();
    agents(&s, &json!({"version": 1, "readAll": true}));
    let flags = Options {
        grants: McpGrants {
            read: vec!["main:apps/tasks".into()],
            ..McpGrants::default()
        },
        ..Options::default()
    };
    let client = connect(dispatcher(&s), flags, true).await;
    let secret = call(&client, "arti_read", json!({"ref": "main:notes/secret.md"})).await;
    assert_eq!(secret["structuredContent"]["reason"], "forbidden");
    client.cancel().await.unwrap();
}

/// A client started `--as scout` holds scout's set alone, read again when
/// the settings change: a set removed leaves it nothing, and one made
/// again under the name is read as it is then. An app it makes is
/// recorded in its own set, never in the shared one (`spec/mcp.md` §2).
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_holds_its_own_set_read_again_and_its_new_app_is_recorded_there() {
    let s = workspace();
    agents(
        &s,
        &json!({"version": 1, "readAll": true,
                "named": {"scout": {"folders": [{"ref": "main:notes"}], "createApps": true}}}),
    );
    let scout = Options {
        agent: Some("scout".into()),
        ..Options::default()
    };
    let client = connect(dispatcher(&s), scout, true).await;
    let secret = json!({"ref": "main:notes/secret.md"});
    let board = json!({"ref": "main:apps/tasks/data/board.json"});
    let read = call(&client, "arti_read", secret.clone()).await;
    assert_eq!(
        read["structuredContent"]["content"], "secret words",
        "{read}"
    );
    let read = call(&client, "arti_read", board.clone()).await;
    assert_eq!(
        read["structuredContent"]["reason"], "forbidden",
        "the shared set is not its"
    );
    let made = call(
        &client,
        "arti_create_app",
        json!({"name": "Habits", "html": "<p>"}),
    )
    .await;
    assert_eq!(made["isError"], false, "{made}");
    let recorded: Value = serde_json::from_str(&s.text("state/agents.json")).unwrap();
    assert_eq!(
        recorded["named"]["scout"]["apps"],
        json!([{"ref": "main:apps/habits", "visible": true, "edit": true, "code": true}])
    );
    assert!(
        recorded.get("apps").is_none(),
        "not the shared set: {recorded}"
    );

    agents(&s, &json!({"version": 1, "readAll": true}));
    let read = call(&client, "arti_read", secret.clone()).await;
    assert_eq!(
        read["structuredContent"]["reason"], "forbidden",
        "its set removed, it holds nothing"
    );
    assert!(!names(&client).await.contains(&"app_main_habits".to_owned()));

    agents(
        &s,
        &json!({"version": 1, "named": {"scout": {"apps": [{"ref": "main:apps/tasks", "visible": true}]}}}),
    );
    let read = call(&client, "arti_read", secret).await;
    assert_eq!(
        read["structuredContent"]["reason"], "forbidden",
        "made again, read as it is"
    );
    let read = call(&client, "arti_read", board).await;
    assert!(read["structuredContent"]["revision"].is_string(), "{read}");
    client.cancel().await.unwrap();
}

/// A Ref a set gives as `"propose"` and as `true` both shows `"propose"`,
/// which is what minting gives there: propose wins (decision 50).
#[tokio::test(flavor = "multi_thread")]
async fn a_ref_given_both_ways_shows_what_minting_gives() {
    let s = workspace();
    agents(
        &s,
        &json!({"version": 1, "named": {
            "scout": {"apps": [
                {"ref": "main:apps/tasks", "visible": true, "edit": "propose"},
                {"ref": "main:apps/tasks", "edit": true, "code": true}
            ]}
        }}),
    );
    let options = Options {
        agent: Some("scout".into()),
        ..Options::default()
    };
    let client = connect(dispatcher(&s), options, true).await;
    let sources = call(&client, "arti_sources", json!({})).await;
    assert_eq!(
        sources["structuredContent"]["access"],
        json!([{"ref": "main:apps/tasks", "visible": true, "edit": "propose", "code": true}]),
        "{sources}"
    );
}

/// An agent whose set gives an app's edits as `"propose"` sees
/// `arti_save` and `arti_delete` as the model, and what it saves waits as
/// a proposal, its text mirror saying so; a set that also gives edits it
/// writes keeps them for app views (decision 50).
#[tokio::test(flavor = "multi_thread")]
async fn a_proposer_sees_save_as_the_model_and_its_save_waits_for_the_user() {
    let s = workspace();
    agents(
        &s,
        &json!({"version": 1, "named": {
            "scout": {"apps": [{"ref": "main:apps/tasks", "visible": true, "edit": "propose"}]},
            "mixed": {"apps": [
                {"ref": "main:apps/tasks", "visible": true, "edit": "propose"},
                {"ref": "main:apps", "edit": true}
            ]}
        }}),
    );
    let as_agent = |name: &str| Options {
        agent: Some(name.into()),
        ..Options::default()
    };
    let client = connect(dispatcher(&s), as_agent("scout"), true).await;
    for name in ["arti_save", "arti_delete"] {
        let listed = tool(&client, name).await;
        assert_eq!(
            listed["_meta"]["ui"]["visibility"],
            json!(["model", "app"]),
            "{name}"
        );
    }
    let sources = call(&client, "arti_sources", json!({})).await;
    assert_eq!(
        sources["structuredContent"]["access"],
        json!([{"ref": "main:apps/tasks", "visible": true, "edit": "propose"}]),
        "{sources}"
    );
    let opened = call(&client, "app_main_tasks", json!({})).await;
    assert_eq!(opened["structuredContent"]["writable"], true, "{opened}");
    let text = opened["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("its saves wait for the user"), "{text}");
    let board = "main:apps/tasks/data/board.json";
    let read = call(&client, "arti_read", json!({"ref": board})).await;
    let base = read["structuredContent"]["revision"].clone();
    let saved = call(
        &client,
        "arti_save",
        json!({"ref": board, "data": {"version": 1, "n": 1}, "baseRevision": base}),
    )
    .await;
    assert_eq!(saved["isError"], false, "{saved}");
    let id = saved["structuredContent"]["proposal"].as_str().unwrap();
    let text = saved["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains(&format!("proposal {id}: kept for the user to accept")),
        "{text}"
    );
    let read = call(&client, "arti_read", json!({"ref": board})).await;
    assert_eq!(read["structuredContent"]["proposal"], id, "{read}");
    client.cancel().await.unwrap();

    let mixed = connect(dispatcher(&s), as_agent("mixed"), true).await;
    for name in ["arti_save", "arti_delete"] {
        let listed = tool(&mixed, name).await;
        assert_eq!(
            listed["_meta"]["ui"]["visibility"],
            json!(["app"]),
            "{name}: shown to the model, it would write where the user kept writing to views"
        );
    }
    mixed.cancel().await.unwrap();
}

/// A place is matched in any spelling: where the user renamed an app's
/// folder by case alone, its tool never says the app is editable directly
/// through a wider entry (`spec/mcp.md` §2).
#[tokio::test(flavor = "multi_thread")]
async fn a_place_in_another_spelling_is_never_written_through_a_wider_entry() {
    let s = workspace();
    agents(
        &s,
        &json!({"version": 1, "named": {
            "scout": {"apps": [
                {"ref": "main:apps/Tasks", "edit": "propose"},
                {"ref": "main:apps", "visible": true, "edit": true}
            ]}
        }}),
    );
    let options = Options {
        agent: Some("scout".into()),
        ..Options::default()
    };
    let client = connect(dispatcher(&s), options, true).await;
    let opened = call(&client, "app_main_tasks", json!({})).await;
    let text = opened["content"][0]["text"].as_str().unwrap();
    assert!(
        !text.ends_with(", editable"),
        "the wider entry would write the app: {text}"
    );
    client.cancel().await.unwrap();
}
