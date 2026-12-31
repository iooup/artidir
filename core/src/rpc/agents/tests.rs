use crate::rpc::{Config, Ctx, Dispatcher, McpGrants};
use crate::testing::Scratch;
use serde_json::{Value, json};

fn settings(s: &Scratch, value: &Value) {
    s.file(
        "state/agents.json",
        &serde_json::to_string_pretty(value).unwrap(),
    );
}

#[test]
fn settings_grant_what_they_name_and_nothing_when_absent_or_broken() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let none = d.agent_settings(&ctx, None);
    assert_eq!(none.grants, McpGrants::default(), "nothing by default");
    assert!(!none.model_writes);

    settings(
        &s,
        &json!({"version": 1, "readAll": false, "createApps": true, "modelWrites": true,
        "folders": [{"ref": "main:notes", "create": true}, {"ref": "disk:far"}, {"ref": "main:inbox"}],
        "apps": [
            {"ref": "main:apps/tasks", "visible": true, "edit": true},
            {"ref": "main:apps/lab", "code": true, "visible": false},
            {"ref": "main:../out", "visible": true}
        ]}),
    );
    let read = d.agent_settings(&ctx, None);
    assert_eq!(
        read.grants,
        McpGrants {
            read: vec!["main:notes".into(), "main:inbox".into()],
            create: vec!["main:notes".into()],
            apps: vec!["main:apps/tasks".into()],
            edit: vec!["main:apps/tasks".into()],
            code: vec!["main:apps/lab".into()],
            create_apps: true,
            ..McpGrants::default()
        },
        "a Ref of no source, or out of one, grants nothing"
    );
    assert!(read.model_writes);

    s.file("state/agents.json", "{ not json");
    assert_eq!(d.agent_settings(&ctx, None).grants, McpGrants::default());
}

#[test]
fn a_change_is_told_by_a_stat_and_then_a_digest() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let before = d.agent_settings(&ctx, None);
    assert!(
        !d.agent_settings_changed(&ctx, &before),
        "absent, still absent"
    );

    let one = json!({"version": 1, "readAll": true});
    settings(&s, &one);
    assert!(d.agent_settings_changed(&ctx, &before), "it appeared");
    let read = d.agent_settings(&ctx, None);
    assert!(read.grants.read_all);
    assert!(!d.agent_settings_changed(&ctx, &read));

    std::thread::sleep(std::time::Duration::from_millis(20));
    settings(&s, &one);
    assert!(
        !d.agent_settings_changed(&ctx, &read),
        "the same bytes written again change nothing"
    );
    assert!(!d.agent_settings_changed(&ctx, &read));

    settings(&s, &json!({"version": 1}));
    assert!(d.agent_settings_changed(&ctx, &read));
    std::fs::remove_file(s.path.join("state/agents.json")).unwrap();
    assert!(d.agent_settings_changed(&ctx, &read), "and gone again");
}

#[test]
fn a_mount_is_a_change_since_it_can_make_a_ref_known() {
    let s = Scratch::new();
    s.dir("far");
    s.dir("state");
    let d = s.machine(s.root_path());
    let ctx = Ctx::background();
    settings(&s, &json!({"version": 1, "folders": [{"ref": "far:."}]}));
    let read = d.agent_settings(&ctx, None);
    assert!(read.grants.read.is_empty(), "no source is named far yet");

    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [{"id": "far", "root": s.path.join("far")}]}).to_string(),
    );
    assert!(d.agent_settings_changed(&ctx, &read));
    assert_eq!(d.agent_settings(&ctx, None).grants.read, ["far:."]);
}

#[test]
fn an_agents_app_is_recorded_once_with_every_grant_and_a_broken_file_is_left_alone() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    assert!(d.record_agent_app(&ctx, "main:apps/made", None));
    let recorded =
        || -> Value { serde_json::from_str(&s.text("state/agents.json").unwrap()).unwrap() };
    assert_eq!(
        recorded()["apps"],
        json!([{"ref": "main:apps/made", "visible": true, "edit": true, "code": true}])
    );
    settings(
        &s,
        &json!({"version": 1, "readAll": true, "apps": [{"ref": "main:apps/made", "visible": true}]}),
    );
    assert!(d.record_agent_app(&ctx, "main:apps/made", None));
    assert_eq!(recorded()["readAll"], true, "the rest stays");
    assert_eq!(
        recorded()["apps"],
        json!([{"ref": "main:apps/made", "visible": true, "edit": true, "code": true}]),
        "once"
    );

    s.file("state/agents.json", "{ not json");
    assert!(!d.record_agent_app(&ctx, "main:apps/other", None));
    assert_eq!(s.text("state/agents.json").unwrap(), "{ not json");
}

/// The app is made by then (`spec/api.md` §3, `app.create`): a request
/// cancelled since does not keep its record from the file.
#[test]
fn an_agents_app_is_recorded_though_its_request_was_cancelled() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    ctx.cancel();
    assert!(d.record_agent_app(&ctx, "main:apps/made", None));
    let recorded: Value = serde_json::from_str(&s.text("state/agents.json").unwrap()).unwrap();
    assert_eq!(
        recorded["apps"],
        json!([{"ref": "main:apps/made", "visible": true, "edit": true, "code": true}])
    );
}

#[test]
fn a_client_can_watch_the_settings_and_hears_each_change() {
    let s = Scratch::new();
    s.dir("state");
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let client = d.mint_mcp(&ctx, "watching", &McpGrants::default()).unwrap();
    let heard = d.notifications(&client);
    let subscription = d.watch_agent_settings(&ctx, &client).unwrap();
    settings(&s, &json!({"version": 1, "readAll": true}));
    let note = heard
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("an invalidation");
    let note: Value = serde_json::from_str(note.text()).unwrap();
    assert_eq!(note["method"], "watch.invalidated");
    assert_eq!(note["params"]["subscription"], subscription);
    assert!(
        !note
            .to_string()
            .contains(&s.path.to_string_lossy().into_owned()),
        "no native path: {note}"
    );

    let none = Dispatcher::new(Config::default()).unwrap();
    assert!(
        none.watch_agent_settings(&ctx, &client).is_none(),
        "no machine state, nothing to watch"
    );
}

/// A named set grants what it names to the agent started as it, and
/// nothing of the shared set; the shared set grants nothing of a named one
/// (`spec/mcp.md` §2).
#[test]
fn a_named_set_grants_its_agent_alone_and_the_shared_set_the_rest() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    settings(
        &s,
        &json!({"version": 1, "readAll": true, "modelWrites": true,
        "apps": [{"ref": "main:apps/tasks", "visible": true, "edit": true}],
        "named": {
            "budget": {"modelWrites": true, "createApps": true,
                "folders": [{"ref": "main:notes", "create": true}],
                "apps": [
                    {"ref": "main:apps/lab", "visible": true, "edit": true, "code": true},
                    {"ref": "main:apps/tasks", "edit": "propose"}
                ]},
            "letters": {}
        }}),
    );
    let shared = d.agent_settings(&ctx, None);
    assert_eq!(
        shared.grants,
        McpGrants {
            read_all: true,
            apps: vec!["main:apps/tasks".into()],
            edit: vec!["main:apps/tasks".into()],
            ..McpGrants::default()
        },
        "the shared set knows nothing of a named one"
    );
    let budget = d.agent_settings(&ctx, Some("budget"));
    assert_eq!(budget.grants.agent.as_deref(), Some("budget"));
    assert!(!budget.grants.read_all, "nothing of the shared set");
    assert_eq!(budget.grants.read, ["main:notes"]);
    assert_eq!(budget.grants.create, ["main:notes"]);
    assert_eq!(budget.grants.apps, ["main:apps/lab"]);
    assert_eq!(
        budget.grants.edit,
        ["main:apps/lab"],
        "a proposal is no write"
    );
    assert_eq!(budget.grants.code, ["main:apps/lab"]);
    assert!(budget.grants.create_apps);
    assert!(budget.model_writes);

    let letters = d.agent_settings(&ctx, Some("letters"));
    assert_eq!(
        letters.grants,
        McpGrants {
            agent: Some("letters".into()),
            ..McpGrants::default()
        },
        "an empty set grants nothing"
    );
    for unknown in ["nobody", "Budget", "-budget", "bud get", "", "../budget"] {
        let none = d.agent_settings(&ctx, Some(unknown));
        assert_eq!(none.grants.read, Vec::<String>::new(), "{unknown:?}");
        assert!(!none.grants.read_all && !none.model_writes, "{unknown:?}");
        assert!(none.grants.apps.is_empty() && none.grants.edit.is_empty());
    }
}

/// A set removed, or made again under its name with other grants, is read
/// again before the next request, as any change of the file is.
#[test]
fn a_named_set_removed_or_made_again_is_read_again() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    settings(
        &s,
        &json!({"version": 1, "named": {"budget": {"readAll": true}}}),
    );
    let before = d.agent_settings(&ctx, Some("budget"));
    assert!(before.grants.read_all);
    settings(&s, &json!({"version": 1, "named": {}}));
    assert!(d.agent_settings_changed(&ctx, &before));
    let gone = d.agent_settings(&ctx, Some("budget"));
    assert!(!gone.grants.read_all, "a set removed grants nothing");
    settings(
        &s,
        &json!({"version": 1, "named": {"budget": {"folders": [{"ref": "main:notes"}]}}}),
    );
    assert!(d.agent_settings_changed(&ctx, &gone));
    let again = d.agent_settings(&ctx, Some("budget"));
    assert!(
        !again.grants.read_all,
        "made again, it grants what it names now"
    );
    assert_eq!(again.grants.read, ["main:notes"]);
}

/// An app a named agent made is recorded in its set alone, so it widens no
/// other client's grants; with its set gone, nothing is written.
#[test]
fn a_named_agents_app_is_recorded_in_its_set_alone() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    settings(
        &s,
        &json!({"version": 1, "apps": [{"ref": "main:apps/tasks", "visible": true}],
        "named": {"budget": {"createApps": true}}}),
    );
    assert!(d.record_agent_app(&ctx, "main:apps/made", Some("budget")));
    let recorded: Value = serde_json::from_str(&s.text("state/agents.json").unwrap()).unwrap();
    assert_eq!(
        recorded["named"]["budget"]["apps"],
        json!([{"ref": "main:apps/made", "visible": true, "edit": true, "code": true}])
    );
    assert_eq!(
        recorded["apps"],
        json!([{"ref": "main:apps/tasks", "visible": true}]),
        "the shared set is left as it was"
    );
    let before = s.text("state/agents.json").unwrap();
    assert!(!d.record_agent_app(&ctx, "main:apps/other", Some("letters")));
    assert_eq!(
        s.text("state/agents.json").unwrap(),
        before,
        "no set, nothing written"
    );
    std::fs::remove_file(s.path.join("state/agents.json")).unwrap();
    assert!(!d.record_agent_app(&ctx, "main:apps/other", Some("budget")));
    assert!(s.text("state/agents.json").is_none(), "no file is made");
}

/// An app a named agent makes is never recorded with more than its set
/// gives where it lands: where an entry at or above it says `"propose"`,
/// its `edit` or `code` stays `"propose"` (`spec/mcp.md` §2).
#[test]
fn a_named_agents_new_app_never_raises_a_grant_to_propose() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let ctx = Ctx::background();
    settings(
        &s,
        &json!({"version": 1, "named": {"budget": {"createApps": true, "apps": [
            {"ref": "main:apps/kept", "visible": false, "edit": "propose", "code": "propose"},
            {"ref": "main:labs", "visible": true, "edit": "propose"},
            {"ref": "main:apps/Drafts", "edit": "propose"},
        ]}}}),
    );
    assert!(d.record_agent_app(&ctx, "main:apps/kept", Some("budget")));
    assert!(d.record_agent_app(&ctx, "main:labs/new", Some("budget")));
    assert!(d.record_agent_app(&ctx, "main:apps/free", Some("budget")));
    // An app made again at a place that names nothing now, in another
    // spelling, is at the place: `app.create` names folders in lowercase.
    assert!(d.record_agent_app(&ctx, "main:apps/drafts", Some("budget")));
    let recorded: Value = serde_json::from_str(&s.text("state/agents.json").unwrap()).unwrap();
    assert_eq!(
        recorded["named"]["budget"]["apps"],
        json!([
            {"ref": "main:apps/kept", "visible": true, "edit": "propose", "code": "propose"},
            {"ref": "main:labs", "visible": true, "edit": "propose"},
            {"ref": "main:apps/Drafts", "edit": "propose"},
            {"ref": "main:labs/new", "visible": true, "edit": "propose", "code": true},
            {"ref": "main:apps/free", "visible": true, "edit": true, "code": true},
            {"ref": "main:apps/drafts", "visible": true, "edit": "propose", "code": true},
        ])
    );
}

/// A named set's `edit` or `code` gives a write for `true` and a proposal
/// for `"propose"` alone: any other value a hand may write gives nothing.
#[test]
fn a_named_set_s_grant_is_true_or_propose_and_nothing_else() {
    let s = Scratch::new();
    s.file("root/apps/lab/app.html", "<p>");
    let d = s.dispatcher();
    let ctx = Ctx::background();
    for junk in [
        json!("write"),
        json!("PROPOSE"),
        json!(1),
        json!(["propose"]),
        json!({"propose": true}),
        json!(false),
        json!(null),
    ] {
        settings(
            &s,
            &json!({"version": 1, "named": {"budget": {"apps": [
                {"ref": "main:apps/lab", "visible": true, "edit": junk, "code": junk},
            ]}}}),
        );
        let got = d.agent_settings(&ctx, Some("budget"));
        assert_eq!(got.grants.apps, ["main:apps/lab"], "{junk}");
        assert!(
            got.grants.edit.is_empty() && got.grants.code.is_empty(),
            "{junk}: {:?}",
            got.grants
        );
    }
}
