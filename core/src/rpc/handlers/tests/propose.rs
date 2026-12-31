//! A named agent's proposals (decision 50): the write it may not make
//! is judged as that write would be and kept, the file unchanged; it
//! reads its own proposals over the disk, and nothing else does.

use super::*;
use crate::rpc::McpGrants;
use crate::testing::tree;

const BOARD: &str = "main:apps/tasks/data/board.json";

fn grants(agent: &str, edit: &str) -> McpGrants {
    let apps = vec!["main:apps/tasks".into(), "main:apps/readonly".into()];
    let mut grants = McpGrants {
        agent: Some(agent.into()),
        apps: apps.clone(),
        ..McpGrants::default()
    };
    match edit {
        "propose" => grants.propose_edit = apps,
        "true" => grants.edit = apps,
        _ => {}
    }
    grants
}

fn minted(h: &Harness, client: &str, grants: &McpGrants) -> Principal {
    h.d.mint_mcp(&Ctx::background(), client, grants).unwrap()
}

/// The workspace's files and their bytes, to show a call left them as
/// they were.
fn files(h: &Harness) -> Vec<(String, Option<String>)> {
    tree(&h.s.root_path())
        .into_keys()
        .map(|rel| {
            let text = h.s.text(&format!("root/{rel}"));
            (rel, text)
        })
        .collect()
}

fn history_of(h: &Harness, target: &str) -> Value {
    h.ok("history.list", json!({"ref": target}))["entries"].clone()
}

#[test]
fn a_proposers_write_is_kept_and_the_file_and_its_history_stay_as_they_were() {
    let h = Harness::with(apps);
    let scout = minted(&h, "x", &grants("scout", "propose"));
    let before = files(&h);
    let base = revision_of("{ \"version\": 1 }");
    let kept = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": BOARD, "content": "{\"version\":1,\"n\":2}", "baseRevision": base}),
        )
        .unwrap();
    let id = kept["proposal"].as_str().unwrap().to_owned();
    assert!(crate::proposals::is_id(&id), "{kept}");
    assert_eq!(kept.get("revision"), None, "no file changed: {kept}");
    assert_eq!(files(&h), before, "the workspace is as it was");
    assert_eq!(history_of(&h, BOARD), json!([]), "nothing is recorded");

    // The proposer reads its proposal; the shell and another agent with
    // the same grants read the disk.
    let mine = h.as_(&scout, "file.read", json!({"ref": BOARD})).unwrap();
    assert_eq!(
        mine,
        json!({"ref": BOARD, "content": "{\"version\":1,\"n\":2}", "encoding": "utf8",
            "revision": revision_of("{\"version\":1,\"n\":2}"), "size": 19,
            "proposal": id, "stale": false})
    );
    let other = minted(&h, "y", &grants("other", "propose"));
    for (who, name) in [(Principal::shell(), "shell"), (other, "other")] {
        let read = h.as_(&who, "file.read", json!({"ref": BOARD})).unwrap();
        assert_eq!(read["content"], "{ \"version\": 1 }", "{name}");
        assert_eq!(read.get("proposal"), None, "{name}");
    }
}

/// Where a set's entries overlap, `"propose"` at or above an app wins over
/// `true`, wider or narrower: the agent proposes there, by every route.
#[test]
fn propose_at_or_above_an_app_wins_over_a_write_that_covers_it() {
    let h = Harness::with(apps);
    let disk = revision_of("{ \"version\": 1 }");
    let mine = revision_of("{\"version\":1,\"n\":1}");
    for (agent, edit, propose) in [
        ("scout", "main:apps", "main:apps/tasks"),
        ("other", "main:apps/tasks", "main:apps"),
    ] {
        let grants = McpGrants {
            agent: Some(agent.into()),
            apps: vec!["main:apps".into()],
            edit: vec![edit.into()],
            propose_edit: vec![propose.into()],
            ..McpGrants::default()
        };
        let scout = minted(&h, "x", &grants);
        let written = h
            .as_(
                &scout,
                "file.write",
                json!({"ref": BOARD, "content": "{\"version\":1,\"n\":1}", "baseRevision": disk}),
            )
            .unwrap();
        assert!(
            written["proposal"].is_string(),
            "{edit} {propose}: {written}"
        );
        // By Ref, over its own proposal; in a view's form, over the disk.
        for args in [
            json!({"ref": BOARD, "data": {"version": 1, "n": 2}, "baseRevision": mine}),
            json!({"app": "main:apps/tasks", "file": "data/board.json",
                "data": {"version": 1, "n": 3}, "baseRevision": disk}),
        ] {
            let saved = tool(&h, &scout, "arti_save", args).unwrap();
            assert!(saved["proposal"].is_string(), "{edit} {propose}: {saved}");
        }
        assert_eq!(
            h.s.text("root/apps/tasks/data/board.json").as_deref(),
            Some("{ \"version\": 1 }"),
            "{edit} {propose}: nothing written"
        );
    }
}

/// A place is matched in any spelling and where it resolves: an app
/// whose folder the user renamed by case alone, or that a link inside the
/// source names, is still at the place, so a wider `true` never writes it
/// directly (`spec/mcp.md` §2).
#[test]
fn a_place_holds_its_app_in_any_spelling_and_where_it_resolves() {
    let h = Harness::with(|s| {
        s.file("root/apps/budget/app.html", "<p>");
        s.file("root/apps/budget/data/x.json", "{}");
        s.file("root/apps/real/app.html", "<p>");
        s.file("root/apps/real/data/x.json", "{}");
        s.symlink("root/apps/link", "real");
    });
    for (place, file) in [
        ("main:apps/Budget", "main:apps/budget/data/x.json"),
        ("main:apps/link", "main:apps/real/data/x.json"),
    ] {
        let grants = McpGrants {
            agent: Some("scout".into()),
            apps: vec!["main:apps".into()],
            edit: vec!["main:apps".into()],
            propose_edit: vec![place.into()],
            ..McpGrants::default()
        };
        let scout = minted(&h, "x", &grants);
        let sent = h.as_(
            &scout,
            "file.write",
            json!({"ref": file, "content": "{\"n\":1}", "baseRevision": revision_of("{}")}),
        );
        assert!(
            sent.as_ref()
                .map_or(true, |out| out.get("revision").is_none()),
            "{place}: written through the wider grant: {sent:?}"
        );
        let on_disk = file.replace("main:", "root/");
        assert_eq!(h.s.text(&on_disk).as_deref(), Some("{}"), "{place}");
    }
}

/// No wider entry writes through to an app nested at a place the set
/// proposes: its code through the outer app's code grant, its data
/// through the outer app's data grant or `--allow-write` alone, or its
/// data through the outer app's code grant (`spec/mcp.md` §2).
#[test]
fn a_wider_entry_never_writes_into_a_nested_place() {
    let h = Harness::with(|s| {
        s.file("root/apps/site/app.html", "<p>");
        s.file("root/apps/site/blog/app.html", "<p>");
        s.file("root/apps/site/blog/data/y.json", "{}");
        s.file("root/apps/site/data/notes/app.html", "<p>");
        s.file("root/apps/site/data/notes/data/z.json", "{}");
    });
    let set = |edit: &str, code: &str, everywhere: bool, propose_edit: &str, propose_code: &str| {
        let list = |r: &str| {
            if r.is_empty() {
                vec![]
            } else {
                vec![r.to_owned()]
            }
        };
        McpGrants {
            agent: Some("scout".into()),
            apps: vec!["main:apps".into()],
            edit: list(edit),
            code: list(code),
            edit_everywhere: everywhere,
            propose_edit: list(propose_edit),
            propose_code: list(propose_code),
            ..McpGrants::default()
        }
    };
    let cases = [
        (
            set("", "main:apps", false, "", "main:apps/site/blog"),
            "main:apps/site/blog",
            "app.html",
            "<p>",
        ),
        (
            set("main:apps", "", false, "main:apps/site/data/notes", ""),
            "main:apps/site/data/notes",
            "data/z.json",
            "{}",
        ),
        (
            set("", "", true, "main:apps/site/data/notes", ""),
            "main:apps/site/data/notes",
            "data/z.json",
            "{}",
        ),
        (
            set("", "main:apps", false, "main:apps/site/blog", ""),
            "main:apps/site/blog",
            "data/y.json",
            "{}",
        ),
    ];
    for (n, (mut grants, app, file, before)) in cases.into_iter().enumerate() {
        // Each its own agent, so no proposal of an earlier case guards it.
        grants.agent = Some(format!("scout-{n}"));
        let scout = minted(&h, "x", &grants);
        let target = format!("{app}/{file}");
        let sent = h.as_(
            &scout,
            "file.write",
            json!({"ref": target, "content": "{\"n\":1}", "baseRevision": revision_of(before)}),
        );
        assert!(
            sent.as_ref().is_ok_and(|out| out["proposal"].is_string()),
            "{target}: {sent:?}"
        );
        let on_disk = target.replace("main:", "root/");
        assert_eq!(h.s.text(&on_disk).as_deref(), Some(before), "{target}");
    }
}

/// An app a named agent makes again at a place its set proposes, which
/// names nothing until then, joins as a proposer there in any spelling:
/// `app.create` names its folder in lowercase (`spec/mcp.md` §2).
#[test]
fn an_app_made_again_at_a_place_in_another_spelling_joins_as_a_proposer() {
    let h = Harness::with(|s| s.dir("root/apps"));
    let grants = McpGrants {
        agent: Some("scout".into()),
        create_apps: true,
        propose_edit: vec!["main:apps/Drafts".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let made = h
        .as_(
            &scout,
            "app.create",
            json!({"name": "Drafts", "files": [{"file": "app.html", "text": "<p>"}]}),
        )
        .unwrap();
    assert_eq!(made["ref"], "main:apps/drafts", "{made}");
    let sent = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": "main:apps/drafts/data/x.json", "content": "{}"}),
        )
        .unwrap();
    assert!(sent["proposal"].is_string(), "{sent}");
    assert_eq!(h.s.text("root/apps/drafts/data/x.json"), None);
}

/// `createApps` is the one grant no place fences, when an app the agent
/// made elsewhere joins as when it is minted: a place that names nothing
/// stays open to the next new app (`spec/mcp.md` §2).
#[test]
fn an_app_made_elsewhere_leaves_a_place_open_to_the_next_new_app() {
    let h = Harness::with(|s| s.dir("root/apps"));
    let grants = McpGrants {
        agent: Some("scout".into()),
        create_apps: true,
        propose_edit: vec!["main:apps/drafts".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let page = json!([{"file": "app.html", "text": "<p>"}]);
    for name in ["Other", "Drafts"] {
        let made = h.as_(&scout, "app.create", json!({"name": name, "files": page}));
        assert!(made.is_ok(), "{name}: {made:?}");
    }
    let sent = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": "main:apps/drafts/data/x.json", "content": "{}"}),
        )
        .unwrap();
    assert!(sent["proposal"].is_string(), "{sent}");
}

/// A place that names nothing yet, written through a link inside the
/// source, is fenced where the link leads, so a wider entry makes nothing
/// there directly (`spec/mcp.md` §2).
#[test]
fn a_place_that_names_nothing_through_a_link_is_fenced_where_it_leads() {
    let h = Harness::with(|s| {
        s.file("root/apps/site/app.html", "<p>");
        s.file("root/apps/site/data/x.json", "{}");
        s.symlink("root/apps/lnk", "site");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        apps: vec!["main:apps".into()],
        edit: vec!["main:apps".into()],
        propose_edit: vec!["main:apps/lnk/data/drafts".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let sent = h.as_(
        &scout,
        "file.create",
        json!({"ref": "main:apps/site/data/drafts/x.json", "content": "{}"}),
    );
    assert!(
        sent.as_ref()
            .map_or(true, |out| out.get("revision").is_none()),
        "{sent:?}"
    );
    assert_eq!(h.s.text("root/apps/site/data/drafts/x.json"), None);
    // The rest of the app's data is written as the wider entry gives it.
    let wrote = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": "main:apps/site/data/x.json", "content": "{\"n\":1}",
                "baseRevision": revision_of("{}")}),
        )
        .unwrap();
    assert!(wrote["revision"].is_string(), "{wrote}");
}

/// An app inside the code of an app whose code is proposed is part of
/// that code: its data is proposed as code is, whatever entry gives its
/// edits, and a delete there, which a proposal of code never holds, is
/// refused, the file kept (`spec/mcp.md` §2).
#[test]
fn an_app_inside_proposed_code_is_part_of_that_code() {
    let h = Harness::with(|s| {
        s.file("root/apps/site/app.html", "<p>");
        s.file("root/apps/site/blog/app.html", "<p>");
        s.file("root/apps/site/blog/data/y.json", "{}");
        s.file("root/apps/site/data/x.json", "{}");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        apps: vec!["main:apps".into()],
        edit: vec!["main:apps".into(), "main:apps/site/blog".into()],
        propose_code: vec!["main:apps/site".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let y = "main:apps/site/blog/data/y.json";
    let sent = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": y, "content": "{\"n\":1}", "baseRevision": revision_of("{}")}),
        )
        .unwrap();
    assert!(sent["proposal"].is_string(), "{sent}");
    let gone = h.as_(
        &scout,
        "file.delete",
        json!({"ref": y, "baseRevision": revision_of("{}")}),
    );
    assert!(gone.is_err(), "{gone:?}");
    assert_eq!(
        h.s.text("root/apps/site/blog/data/y.json").as_deref(),
        Some("{}")
    );
    // The outer app's own data is the kind the place does not name.
    let wrote = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": "main:apps/site/data/x.json", "content": "{\"n\":1}",
                "baseRevision": revision_of("{}")}),
        )
        .unwrap();
    assert!(wrote["revision"].is_string(), "{wrote}");
}

/// A create-only folder where a set proposes meets the walk a create-only
/// folder's create meets: it keeps no proposal of a file a manifest at or
/// above it names as its entry, in any spelling, and keeps any other
/// (`spec/capabilities.md` §1, `spec/refs-and-storage.md` §10).
#[test]
fn a_proposed_create_meets_the_walk_a_create_meets() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/x/arti.json",
            r#"{ "arti": 2, "entry": "data/pages/index.html" }"#,
        );
        s.dir("root/apps/x/data/pages");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        create: vec!["main:apps/x/data/pages".into()],
        propose_edit: vec!["main:apps/x".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let create = |r: &str| h.as_(&scout, "file.create", json!({"ref": r, "content": "x"}));
    for refused in [
        "main:apps/x/data/pages/index.html",
        "main:apps/x/data/pages/INDEX.html",
    ] {
        let sent = create(refused);
        assert!(
            sent.as_ref()
                .is_err_and(|(reason, _)| reason == "forbidden"),
            "{refused}: {sent:?}"
        );
    }
    let kept = create("main:apps/x/data/pages/note.md").unwrap();
    assert!(kept["proposal"].is_string(), "{kept}");
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(
        listed["proposals"].as_array().map(Vec::len),
        Some(1),
        "{listed}"
    );
}

/// Inside a place, the kind its entry names is proposed for each app at
/// or under it when the set is minted: an app the agent makes there with
/// its own `code` grant is written by that grant until the next minting,
/// which proposes it (`spec/mcp.md` §2).
#[test]
fn an_app_made_by_a_code_grant_inside_a_place_is_proposed_from_the_next_minting() {
    let h = Harness::with(|s| {
        s.file("root/apps/o/app.html", "<p>o</p>");
        s.dir("root/apps/o/sub/data");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        apps: vec!["main:apps/o".into()],
        code: vec!["main:apps/o".into()],
        propose_edit: vec!["main:apps".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let made = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": "main:apps/o/sub/app.html", "content": "<p>sub</p>"}),
        )
        .unwrap();
    assert!(made["revision"].is_string(), "{made}");
    let state = "main:apps/o/sub/data/state.json";
    let before = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": state, "content": "{}"}),
        )
        .unwrap();
    assert!(
        before["revision"].is_string(),
        "written until minted: {before}"
    );
    let again = minted(&h, "x", &grants);
    let after = h
        .as_(
            &again,
            "file.write",
            json!({"ref": state, "content": "{\"n\":1}", "baseRevision": revision_of("{}")}),
        )
        .unwrap();
    assert!(
        after["proposal"].is_string(),
        "proposed once minted: {after}"
    );
}

/// A write or a delete a create-only folder's proposer may not propose
/// passes only over its own proposed create: any other is refused as the
/// write it is, whatever the file and the base, and nothing is kept.
#[test]
fn a_create_only_proposer_writes_and_deletes_nothing_but_its_own_create() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/x/arti.json",
            r#"{ "arti": 2, "entry": "pages/index.html" }"#,
        );
        s.file("root/apps/x/pages/there.md", "there");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        create: vec!["main:apps/x/pages".into()],
        propose_edit: vec!["main:apps/x".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let there = "main:apps/x/pages/there.md";
    let absent = "main:apps/x/pages/absent.md";
    let refused = |method: &str, params: Value| {
        let answer = h.as_(&scout, method, params.clone());
        let Err((reason, data)) = &answer else {
            panic!("{method} {params}: {answer:?}");
        };
        assert_eq!(reason, "forbidden", "{method} {params}: {data}");
        assert_eq!(data["detail"], "not_granted", "{method} {params}: {data}");
        assert!(data.get("current").is_none(), "{data}");
    };
    for base in [revision_of("there"), revision_of("other")] {
        refused(
            "file.write",
            json!({"ref": there, "content": "y", "baseRevision": base}),
        );
        refused("file.delete", json!({"ref": there, "baseRevision": base}));
    }
    refused(
        "file.write",
        json!({"ref": absent, "content": "y", "baseRevision": revision_of("y")}),
    );
    refused(
        "file.delete",
        json!({"ref": absent, "baseRevision": revision_of("y")}),
    );
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(listed["proposals"], json!([]), "{listed}");
    assert_eq!(
        h.s.text("root/apps/x/pages/there.md").as_deref(),
        Some("there")
    );
}

/// Under `code: "propose"`, which holds no delete, the agent still
/// withdraws its own proposed create, and changes it through
/// `arti_update_app` as through `file.write`: withdrawing writes nothing.
#[test]
fn a_code_proposer_changes_and_withdraws_its_own_proposed_create() {
    let h = Harness::with(|s| {
        s.file("root/apps/x/app.html", "<p>x</p>");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        apps: vec!["main:apps/x".into()],
        propose_code: vec!["main:apps/x".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let page = "main:apps/x/more.html";
    let made = h
        .as_(&scout, "file.create", json!({"ref": page, "content": "a"}))
        .unwrap();
    assert!(made["proposal"].is_string(), "{made}");
    let updated = h
        .as_(
            &scout,
            "tool.call",
            json!({"name": "arti_update_app", "arguments": {
                "app": "main:apps/x", "file": "more.html", "text": "b",
                "baseRevision": revision_of("a"),
            }}),
        )
        .unwrap();
    assert!(updated["proposal"].is_string(), "{updated}");
    let on_disk = h.as_(
        &scout,
        "file.delete",
        json!({"ref": "main:apps/x/app.html", "baseRevision": revision_of("<p>x</p>")}),
    );
    assert!(
        on_disk
            .as_ref()
            .is_err_and(|(reason, _)| reason == "forbidden"),
        "{on_disk:?}"
    );
    let withdrawn = h
        .as_(
            &scout,
            "file.delete",
            json!({"ref": page, "baseRevision": revision_of("b")}),
        )
        .unwrap();
    assert!(withdrawn.get("proposal").is_none(), "{withdrawn}");
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(listed["proposals"], json!([]), "{listed}");
}

/// A create-only folder's proposer changes and withdraws its own proposed
/// create: a write over it stays a create, judged by the walk again, so
/// once a manifest names the file it is refused (`spec/refs-and-storage.md`
/// §10).
#[test]
fn a_create_only_proposer_changes_and_withdraws_its_own_proposed_create() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/x/arti.json",
            r#"{ "arti": 2, "entry": "data/pages/index.html" }"#,
        );
        s.dir("root/apps/x/data/pages");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        create: vec!["main:apps/x/data/pages".into()],
        propose_edit: vec!["main:apps/x".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let note = "main:apps/x/data/pages/note.md";
    let made = h
        .as_(&scout, "file.create", json!({"ref": note, "content": "x"}))
        .unwrap();
    assert!(made["proposal"].is_string(), "{made}");
    let changed = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": note, "content": "y", "baseRevision": revision_of("x")}),
        )
        .unwrap();
    assert!(changed["proposal"].is_string(), "{changed}");
    h.s.file(
        "root/apps/x/arti.json",
        r#"{ "arti": 2, "entry": "data/pages/note.md" }"#,
    );
    let refused = h.as_(
        &scout,
        "file.write",
        json!({"ref": note, "content": "z", "baseRevision": revision_of("y")}),
    );
    assert!(
        refused
            .as_ref()
            .is_err_and(|(reason, _)| reason == "forbidden"),
        "{refused:?}"
    );
    let withdrawn = h
        .as_(
            &scout,
            "file.delete",
            json!({"ref": note, "baseRevision": revision_of("y")}),
        )
        .unwrap();
    assert!(withdrawn.get("proposal").is_none(), "{withdrawn}");
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(listed["proposals"], json!([]), "{listed}");
    assert_eq!(h.s.text("root/apps/x/data/pages/note.md"), None);
}

/// An accept judges a proposed create again by the walk: once a manifest
/// names the file as its entry, a create a create-only folder proposed is
/// stale, and nothing is written (`spec/refs-and-storage.md` §10).
#[test]
fn an_accept_judges_a_proposed_create_by_the_walk_again() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/x/arti.json",
            r#"{ "arti": 2, "entry": "data/pages/index.html" }"#,
        );
        s.dir("root/apps/x/data/pages");
    });
    let grants = McpGrants {
        agent: Some("scout".into()),
        create: vec!["main:apps/x/data/pages".into()],
        propose_edit: vec!["main:apps/x".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let kept = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": "main:apps/x/data/pages/new.html", "content": "<p>"}),
        )
        .unwrap();
    let id = kept["proposal"].as_str().unwrap().to_owned();
    h.s.file(
        "root/apps/x/arti.json",
        r#"{ "arti": 2, "entry": "data/pages/new.html" }"#,
    );
    let answer = h.ok("proposals.accept", json!({"ids": [id]}));
    assert_eq!(answer["proposals"][0]["state"], "stale", "{answer}");
    assert_eq!(answer["proposals"][0]["detail"], "level", "{answer}");
    assert_eq!(h.s.text("root/apps/x/data/pages/new.html"), None);
}

#[test]
fn a_proposers_next_write_is_guarded_by_its_proposal_and_keeps_its_base() {
    let h = Harness::with(apps);
    let scout = minted(&h, "x", &grants("scout", "propose"));
    let disk = revision_of("{ \"version\": 1 }");
    let one = "{\"version\":1,\"n\":1}";
    let first = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": BOARD, "content": one, "baseRevision": disk}),
        )
        .unwrap();
    let (why, data) = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": BOARD, "content": "{\"version\":1}", "baseRevision": disk}),
        )
        .unwrap_err();
    assert_eq!(why, "conflict", "{data}");
    assert_eq!(
        data["current"],
        json!({"revision": revision_of(one), "content": one}),
        "guarded by its own proposal"
    );
    let two = "{\"version\":1,\"n\":2}";
    let second = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": BOARD, "content": two, "baseRevision": revision_of(one)}),
        )
        .unwrap();
    assert_ne!(
        second["proposal"], first["proposal"],
        "a new version, a new id"
    );
    let mine = h.as_(&scout, "file.read", json!({"ref": BOARD})).unwrap();
    assert_eq!(
        (mine["content"].as_str(), &mine["stale"]),
        (Some(two), &json!(false))
    );

    // The disk moves: the proposal, still made against the first base,
    // reads as stale.
    h.ok(
        "file.write",
        json!({"ref": BOARD, "content": "{\"version\":1,\"by\":\"you\"}", "baseRevision": disk}),
    );
    let mine = h.as_(&scout, "file.read", json!({"ref": BOARD})).unwrap();
    assert_eq!(
        (mine["content"].as_str(), &mine["stale"]),
        (Some(two), &json!(true))
    );
}

#[test]
fn a_proposed_delete_reads_as_no_file_and_a_proposed_create_withdrawn_is_gone() {
    let h = Harness::with(apps);
    let scout = minted(&h, "x", &grants("scout", "propose"));
    let before = files(&h);
    let disk = revision_of("{ \"version\": 1 }");
    let deleted = h
        .as_(
            &scout,
            "file.delete",
            json!({"ref": BOARD, "baseRevision": disk}),
        )
        .unwrap();
    let id = deleted["proposal"].as_str().unwrap();
    let (why, data) = h
        .as_(&scout, "file.read", json!({"ref": BOARD}))
        .unwrap_err();
    assert_eq!(
        (why.as_str(), data["proposal"].as_str()),
        ("not_found", Some(id))
    );
    assert_eq!(h.ok("file.read", json!({"ref": BOARD}))["revision"], disk);
    let (why, _) = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": BOARD, "content": "{}", "baseRevision": disk}),
        )
        .unwrap_err();
    assert_eq!(
        why, "not_found",
        "a file proposed deleted has no revision to write over"
    );
    // A create over its own proposed delete proposes a replace again.
    let again = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": BOARD, "content": "{\"version\":1,\"back\":true}"}),
        )
        .unwrap();
    assert!(again["proposal"].is_string(), "{again}");
    let mine = h.as_(&scout, "file.read", json!({"ref": BOARD})).unwrap();
    assert_eq!(mine["stale"], false, "kept the delete's base: {mine}");

    let new = "main:apps/tasks/data/new/today.json";
    let made = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": new, "content": "{\"a\":1}"}),
        )
        .unwrap();
    assert!(made["proposal"].is_string(), "{made}");
    assert!(!h.s.exists("root/apps/tasks/data/new"), "no folder is made");
    let mine = h.as_(&scout, "file.read", json!({"ref": new})).unwrap();
    assert_eq!(mine["content"], "{\"a\":1}");
    let (why, _) = h
        .as_(&scout, "file.create", json!({"ref": new, "content": "{}"}))
        .unwrap_err();
    assert_eq!(why, "exists", "its own proposal stands for the file");
    let withdrawn = h
        .as_(
            &scout,
            "file.delete",
            json!({"ref": new, "baseRevision": revision_of("{\"a\":1}")}),
        )
        .unwrap();
    assert_eq!(withdrawn, json!({}), "a create withdrawn is no proposal");
    let (why, data) = h.as_(&scout, "file.read", json!({"ref": new})).unwrap_err();
    assert_eq!((why.as_str(), data.get("proposal")), ("not_found", None));
    assert_eq!(files(&h), before);
}

/// What a writer and a proposer are each told for a write that fails:
/// the same reason and the same data, whichever refuses it.
#[test]
fn a_proposer_meets_every_refusal_a_writer_meets() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/notes.md", "x");
        s.file("root/outside/secret.md", "s");
        s.symlink("root/apps/tasks/data/away.md", "../../../outside/secret.md");
        s.file("root/apps/tasks/data/deep/1/2/3/4/5/6/7/8/x.md", "deep");
        desk(s);
    });
    let mut writing = grants("writer", "true");
    writing.edit.push("main:apps/desk".into());
    let mut proposing = grants("scout", "propose");
    proposing.propose_edit.push("main:apps/desk".into());
    let writer = minted(&h, "w", &writing);
    let scout = minted(&h, "x", &proposing);
    let board = revision_of("{ \"version\": 1 }");
    let big = "x".repeat(usize::try_from(crate::limits::WRITE_MAX_BYTES).unwrap() + 1);
    let cases: Vec<(&str, &str, Value)> = vec![
        (
            "schema",
            "file.write",
            json!({"ref": BOARD, "content": "{\"version\":2}", "baseRevision": board}),
        ),
        (
            "json",
            "file.write",
            json!({"ref": BOARD, "content": "{ not", "baseRevision": board}),
        ),
        (
            "conflict",
            "file.write",
            json!({"ref": BOARD, "content": "{\"version\":1}", "baseRevision": revision_of("other")}),
        ),
        (
            "too large",
            "file.write",
            json!({"ref": "main:apps/tasks/data/notes.md", "content": big, "baseRevision": revision_of("x")}),
        ),
        (
            "outside data",
            "file.write",
            json!({"ref": "main:apps/tasks/app.html", "content": "<p>", "baseRevision": revision_of("<p>")}),
        ),
        (
            "manifest",
            "file.create",
            json!({"ref": "main:apps/tasks/data/arti.json", "content": "{"}),
        ),
        (
            "ignored manifest",
            "file.write",
            json!({"ref": "main:apps/readonly/data/notes.md", "content": "y", "baseRevision": revision_of("x")}),
        ),
        (
            "not found",
            "file.write",
            json!({"ref": "main:apps/tasks/data/none.md", "content": "y", "baseRevision": revision_of("x")}),
        ),
        (
            "exists",
            "file.create",
            json!({"ref": BOARD, "content": "{\"version\":1}"}),
        ),
        (
            "link",
            "file.write",
            json!({"ref": "main:apps/tasks/data/away.md", "content": "y", "baseRevision": revision_of("s")}),
        ),
        (
            "too deep",
            "file.create",
            json!({"ref": "main:apps/tasks/data/deep/1/2/3/4/5/6/7/8/9/x.md", "content": "y"}),
        ),
        (
            "delete conflict",
            "file.delete",
            json!({"ref": BOARD, "baseRevision": revision_of("other")}),
        ),
        (
            "delete link",
            "file.delete",
            json!({"ref": "main:apps/tasks/data/away.md", "baseRevision": revision_of("s")}),
        ),
        (
            "window only",
            "file.create",
            json!({"ref": ANSWER, "content": "{\"version\": 1}"}),
        ),
    ];
    let before = files(&h);
    for (what, method, params) in cases {
        let written = h.as_(&writer, method, params.clone());
        let proposed = h.as_(&scout, method, params);
        let Err(written) = written else {
            panic!("{what}: the writer was not refused: {written:?}");
        };
        assert_eq!(proposed, Err(written), "{what}");
    }
    assert_eq!(files(&h), before);
    let store = h.s.path.join("state/proposals/scout");
    let kept: Vec<_> = std::fs::read_dir(&store)
        .map(|d| d.filter_map(Result::ok).map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(
        kept.iter().all(|n| n.to_string_lossy().starts_with('.')),
        "nothing refused is kept: {kept:?}"
    );
}

pub(super) const ANSWER: &str =
    "main:apps/desk/data/outbox/a-72449e00c33658fb97246f6bf6663dd5.json";

/// An app that only a window answers (`spec/format.md` §3.5).
pub(super) fn desk(s: &Scratch) {
    s.file("root/apps/desk/app.html", "<p>desk</p>");
    s.file(
        "root/apps/desk/arti.json",
        r#"{"arti": 2, "outbox": {"folder": "outbox", "receipts": "receipts.json"},
            "waiting": {"file": "waiting.json", "answers": "window"}}"#,
    );
    s.file(
        "root/apps/desk/data/waiting.json",
        r#"{"version": 1, "items": []}"#,
    );
}

/// A create in an app's `data/` that holds `DataMaxFiles` files is refused
/// to a proposer as to a writer.
#[test]
fn a_proposer_is_held_to_data_max_files_as_a_writer_is() {
    let h = Harness::with(apps);
    for n in 0..crate::limits::as_usize::DATA_MAX_FILES - 1 {
        h.s.file(&format!("root/apps/tasks/data/many/{n}.md"), "");
    }
    let writer = minted(&h, "w", &grants("writer", "true"));
    let scout = minted(&h, "x", &grants("scout", "propose"));
    let new = json!({"ref": "main:apps/tasks/data/one-more.md", "content": "x"});
    let written = h.as_(&writer, "file.create", new.clone()).unwrap_err();
    assert_eq!(written.0, "too_large", "{written:?}");
    assert_eq!(h.as_(&scout, "file.create", new), Err(written));
}

/// `propose` passes for `file.write`, `file.create`, and `file.delete`
/// and for nothing else: each other method that changes a file and that
/// an agent may call asks for its own op.
#[test]
fn propose_passes_for_the_file_methods_and_no_other() {
    use crate::rpc::api::{METHODS, MethodOp};
    let changing: Vec<&str> = METHODS
        .iter()
        .filter(|m| {
            matches!(m.op, MethodOp::Of(Op::Write | Op::Create | Op::Delete))
                && m.principals.iter().any(|p| {
                    matches!(
                        p,
                        crate::policy::PrincipalKind::Mcp | crate::policy::PrincipalKind::Cli
                    )
                })
        })
        .map(|m| m.name)
        .collect();
    assert_eq!(
        changing,
        ["app.create", "file.create", "file.delete", "file.write"],
        "a method that changes files and that an agent calls must be \
         judged here: it diverts to a proposal, or it refuses one"
    );
    let h = Harness::with(apps);
    let scout = minted(
        &h,
        "x",
        &McpGrants {
            propose_code: vec!["main:apps".into()],
            ..grants("scout", "propose")
        },
    );
    let (why, _) = h
        .as_(&scout, "app.create", json!({"name": "Mine"}))
        .unwrap_err();
    assert_eq!(why, "forbidden", "a proposer makes no app");
}

fn names(listed: &Value) -> Vec<(String, Value)> {
    listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap().to_owned(), e["size"].clone()))
        .collect()
}

/// The tools propose as the file methods do: `arti_save` and `arti_delete`
/// by Ref guarded by the proposer's own proposal, in an app's form by the
/// disk; `arti_update_app` for an app whose code it may only propose.
/// What it reads by Ref is its proposal; in an app's form, the disk.
#[test]
fn the_tools_propose_and_read_by_ref_over_the_proposal_and_by_app_from_the_disk() {
    let h = Harness::with(apps);
    let scout = minted(
        &h,
        "x",
        &McpGrants {
            propose_code: vec!["main:apps/tasks".into()],
            ..grants("scout", "propose")
        },
    );
    let before = files(&h);
    let disk = revision_of("{ \"version\": 1 }");
    let saved = tool(
        &h,
        &scout,
        "arti_save",
        json!({"ref": BOARD, "data": {"version": 1, "n": 1}, "baseRevision": disk}),
    )
    .unwrap();
    assert_eq!(saved.get("revision"), None, "{saved}");
    let id = saved["proposal"].as_str().unwrap().to_owned();
    let read = tool(&h, &scout, "arti_read", json!({"ref": BOARD})).unwrap();
    assert_eq!(read["proposal"], id.as_str(), "{read}");
    assert_eq!(read["content"], json!({"version": 1, "n": 1}));
    let many = tool(&h, &scout, "arti_read_many", json!({"refs": [BOARD]})).unwrap();
    assert_eq!(many["files"][0]["proposal"], id.as_str(), "{many}");
    let viewed = tool(
        &h,
        &scout,
        "arti_read",
        json!({"app": "main:apps/tasks", "file": "data/board.json"}),
    )
    .unwrap();
    assert_eq!(
        viewed["content"],
        json!({"version": 1}),
        "a view reads the disk"
    );
    assert_eq!(viewed.get("proposal"), None);

    // In an app's form a save is guarded by the disk.
    let (why, _) = tool(
        &h,
        &scout,
        "arti_save",
        json!({"app": "main:apps/tasks", "file": "data/board.json",
            "data": {"version": 1}, "baseRevision": read["revision"]}),
    )
    .unwrap_err();
    assert_eq!(
        why, "conflict",
        "the disk is not at the proposal's revision"
    );
    let viewed_save = tool(
        &h,
        &scout,
        "arti_save",
        json!({"app": "main:apps/tasks", "file": "data/board.json",
            "data": {"version": 1, "from": "view"}, "baseRevision": disk}),
    )
    .unwrap();
    assert!(viewed_save["proposal"].is_string(), "{viewed_save}");

    let deleted = tool(
        &h,
        &scout,
        "arti_delete",
        json!({"app": "main:apps/tasks", "file": "data/board.json", "baseRevision": disk}),
    )
    .unwrap();
    assert!(deleted["proposal"].is_string(), "{deleted}");
    assert_eq!(deleted["file"], "data/board.json");

    let updated = tool(
        &h,
        &scout,
        "arti_update_app",
        json!({"app": "main:apps/tasks", "text": "<p>new</p>", "baseRevision": revision_of("<p>")}),
    )
    .unwrap();
    assert!(updated["proposal"].is_string(), "{updated}");
    assert_eq!(updated.get("issues"), None, "the app is unchanged");
    let entry = tool(
        &h,
        &scout,
        "arti_read",
        json!({"ref": "main:apps/tasks/app.html"}),
    )
    .unwrap();
    assert_eq!(entry["content"], "<p>new</p>");
    assert_eq!(files(&h), before, "every tool left the workspace as it was");
}

/// A listing by Ref shows the proposer its own proposals over the disk:
/// a file proposed deleted left out, one changed with its new size, one
/// made added, and the folder a create would make; the shell and another
/// agent list the disk.
/// A create over the agent's own proposed delete is kept as a write, so
/// it is judged as the write it becomes: a set that now proposes only
/// creates there cannot turn it into a proposed write.
#[test]
fn a_create_over_a_proposed_delete_must_be_proposable_as_a_write() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/notes.md", "x");
    });
    let notes = "main:apps/tasks/data/notes.md";
    let scout = minted(&h, "x", &grants("scout", "propose"));
    h.as_(
        &scout,
        "file.delete",
        json!({"ref": notes, "baseRevision": revision_of("x")}),
    )
    .unwrap();
    let creates_only = McpGrants {
        agent: Some("scout".into()),
        apps: vec!["main:apps/tasks".into()],
        propose_code: vec!["main:apps/tasks".into()],
        create: vec!["main:apps/tasks/data".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &creates_only);
    let refused = h.as_(&scout, "file.create", json!({"ref": notes, "content": "y"}));
    assert_eq!(
        refused.as_ref().err().map(|(reason, _)| reason.as_str()),
        Some("forbidden"),
        "{refused:?}"
    );
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(listed["proposals"][0]["op"], "delete", "{listed}");
}

/// A create-only folder at or under a place the set proposes is proposed
/// too: a file made directly inside it is kept as a proposal.
#[test]
fn a_create_only_folder_where_the_set_proposes_is_proposed() {
    let h = Harness::with(apps);
    let grants = McpGrants {
        create: vec!["main:apps/tasks/data".into()],
        ..grants("scout", "propose")
    };
    let scout = minted(&h, "x", &grants);
    let made = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": "main:apps/tasks/data/new.md", "content": "hello"}),
        )
        .unwrap();
    assert!(made["proposal"].is_string(), "{made}");
    assert_eq!(h.s.text("root/apps/tasks/data/new.md"), None);
}

/// A create-only folder's proposal names no app, since its grant is
/// minted for none, though the folder lies in the data of an app whose
/// code the set proposes; an accept judges it as a create-only folder's.
#[test]
fn a_create_only_folders_proposal_names_no_app() {
    let h = Harness::with(apps);
    let grants = McpGrants {
        agent: Some("scout".into()),
        create: vec!["main:apps/tasks/data".into()],
        propose_code: vec!["main:apps/tasks".into()],
        ..McpGrants::default()
    };
    let scout = minted(&h, "x", &grants);
    let made = h
        .as_(
            &scout,
            "file.create",
            json!({"ref": "main:apps/tasks/data/new.md", "content": "hello"}),
        )
        .unwrap();
    let id = made["proposal"].as_str().unwrap().to_owned();
    let listed = h.ok("proposals.list", json!({}));
    assert!(listed["proposals"][0].get("app").is_none(), "{listed}");
    let read = h.ok("proposals.read", json!({"id": id}));
    assert!(read.get("app").is_none(), "{read}");
    let done = h.ok("proposals.accept", json!({"ids": [id]}));
    assert_eq!(done["proposals"][0]["state"], "accepted", "{done}");
    assert_eq!(
        h.s.text("root/apps/tasks/data/new.md").as_deref(),
        Some("hello")
    );
}

/// A view under a set that proposes may save, its saves kept as
/// proposals: InitialState says the app and its files are writable, as
/// for a set that writes, and nothing for a set that does neither; and it
/// says, before any save, that its saves wait for the user.
#[test]
fn a_view_under_a_set_that_proposes_is_told_it_may_save() {
    let h = Harness::with(apps);
    for (edit, writable) in [("propose", true), ("true", true), ("none", false)] {
        let scout = minted(&h, "x", &grants("scout", edit));
        let state = h
            .as_(&scout, "app.state", json!({"ref": "main:apps/tasks"}))
            .unwrap();
        assert_eq!(state["writable"], writable, "{edit}: {state}");
        assert_eq!(
            state.get("proposes"),
            (edit == "propose").then_some(&json!(true)),
            "{edit}: {state}"
        );
        let board = state["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["file"] == "data/board.json")
            .cloned()
            .unwrap_or_else(|| panic!("{state}"));
        assert_eq!(board["writable"], writable, "{edit}: {state}");
    }
}

/// A proposal the agent made where its set no longer proposes is not read
/// over the disk, in a listing as in a read: there it writes.
#[test]
fn a_proposal_where_the_set_now_writes_is_not_read_over_the_disk() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/notes.md", "x");
    });
    let scout = minted(&h, "x", &grants("scout", "propose"));
    let notes = "main:apps/tasks/data/notes.md";
    h.as_(
        &scout,
        "file.delete",
        json!({"ref": notes, "baseRevision": revision_of("x")}),
    )
    .unwrap();
    let writes = McpGrants {
        propose_code: vec!["main:apps/tasks".into()],
        ..grants("scout", "true")
    };
    let scout = minted(&h, "x", &writes);
    let listed = h
        .as_(
            &scout,
            "catalog.list",
            json!({"ref": "main:apps/tasks/data"}),
        )
        .unwrap();
    assert!(
        names(&listed).iter().any(|(name, _)| name == "notes.md"),
        "{listed}"
    );
    let read = h.as_(&scout, "file.read", json!({"ref": notes})).unwrap();
    assert_eq!(read.get("proposal"), None, "{read}");
}

#[test]
fn a_proposer_lists_its_proposals_over_the_disk_and_no_one_else_does() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/notes.md", "x");
    });
    let scout = minted(&h, "x", &grants("scout", "propose"));
    let data = "main:apps/tasks/data";
    h.as_(
        &scout,
        "file.delete",
        json!({"ref": "main:apps/tasks/data/notes.md", "baseRevision": revision_of("x")}),
    )
    .unwrap();
    h.as_(
        &scout,
        "file.write",
        json!({"ref": BOARD, "content": "{\"version\":1,\"n\":12}", "baseRevision": revision_of("{ \"version\": 1 }")}),
    )
    .unwrap();
    for made in [
        "main:apps/tasks/data/new.md",
        "main:apps/tasks/data/week/mon.md",
    ] {
        h.as_(
            &scout,
            "file.create",
            json!({"ref": made, "content": "hello"}),
        )
        .unwrap();
    }
    let mine = h.as_(&scout, "catalog.list", json!({"ref": data})).unwrap();
    assert_eq!(
        names(&mine),
        [
            ("board.json".to_owned(), json!(20)),
            ("new.md".to_owned(), json!(5)),
            ("week".to_owned(), Value::Null),
        ]
    );
    let week = h
        .as_(
            &scout,
            "catalog.list",
            json!({"ref": "main:apps/tasks/data/week"}),
        )
        .unwrap_err();
    assert_eq!(
        week.0, "not_found",
        "only the listing above shows what a create would make"
    );
    let tooled = tool(&h, &scout, "arti_list", json!({"ref": data})).unwrap();
    assert_eq!(names(&tooled), names(&mine));
    let other = minted(&h, "y", &grants("other", "propose"));
    for (who, name) in [(Principal::shell(), "shell"), (other, "other")] {
        let disk = h.as_(&who, "catalog.list", json!({"ref": data})).unwrap();
        assert_eq!(
            names(&disk),
            [
                ("board.json".to_owned(), json!(16)),
                ("notes.md".to_owned(), json!(1)),
            ],
            "{name}"
        );
    }
}

/// Nothing but the proposer's own reads by Ref sees a proposal: what it
/// reads in an app's form, search, and history read the disk, for the
/// proposer too.
#[test]
fn no_other_read_sees_a_proposal() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/notes.md", "unicornfish on disk\n");
    });
    let scout = minted(&h, "x", &grants("scout", "propose"));
    h.as_(
        &scout,
        "file.write",
        json!({"ref": "main:apps/tasks/data/notes.md", "content": "zebracorn proposed\n",
            "baseRevision": revision_of("unicornfish on disk\n")}),
    )
    .unwrap();
    for who in [scout.clone(), Principal::shell()] {
        let disk = h
            .as_(
                &who,
                "catalog.search",
                json!({"query": "unicornfish", "content": true}),
            )
            .unwrap();
        assert_eq!(disk["results"].as_array().map(Vec::len), Some(1), "{disk}");
        let found = h
            .as_(
                &who,
                "catalog.search",
                json!({"query": "zebracorn", "content": true}),
            )
            .unwrap();
        assert_eq!(found["results"], json!([]), "{found}");
    }
    h.as_(
        &scout,
        "file.write",
        json!({"ref": BOARD, "content": "{\"version\":1,\"n\":2}",
            "baseRevision": revision_of("{ \"version\": 1 }")}),
    )
    .unwrap();
    let many = tool(
        &h,
        &scout,
        "arti_read_many",
        json!({"app": "main:apps/tasks", "files": ["data/board.json"]}),
    )
    .unwrap();
    assert_eq!(many["files"][0]["content"], json!({"version": 1}), "{many}");
    assert_eq!(history_of(&h, BOARD), json!([]));
    assert_eq!(history_of(&h, "main:apps/tasks/data/notes.md"), json!([]));
}
