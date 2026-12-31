//! Writes judged from the manifests above them (`spec/capabilities.md`
//! §1): a grant minted for an app inside an app touches no file a folder
//! above that app names as its entry, and a create-only folder or a
//! device's documents write no file in an app's code, whatever the
//! folders were when the grant was minted.

use super::*;
use crate::rpc::McpGrants;

const PAGE: &str = "main:apps/hub/inner/data/page.html";
const NOTES: &str = "main:apps/hub/inner/data/notes.json";

/// `hub`, whose manifest names as its entry a page in the `data/` of
/// `inner`, an app inside it.
fn nested(s: &Scratch) {
    s.file(
        "root/apps/hub/arti.json",
        r#"{ "arti": 2, "entry": "inner/data/page.html" }"#,
    );
    s.file("root/apps/hub/inner/app.html", "<p>inner</p>\n");
    s.file("root/apps/hub/inner/data/page.html", "<p>hub</p>\n");
    s.file("root/apps/hub/inner/data/notes.json", "{}");
}

fn minted(h: &Harness, grants: McpGrants) -> Principal {
    h.d.mint_mcp(&Ctx::background(), "c", &grants).unwrap()
}

fn reason(answer: Result<Value, (String, Value)>) -> String {
    match answer {
        Ok(result) => panic!("not refused: {result}"),
        Err((reason, _)) => reason,
    }
}

/// An app's `data/` is its own, but not a file in it that a folder above
/// the app names as its entry: the page of the app around it. A grant
/// minted for the inner app writes, deletes, and makes again no such
/// file, in any spelling, and every other file of its `data/` is its own.
#[test]
fn a_grant_for_an_app_inside_an_app_touches_no_entry_a_folder_above_names() {
    let h = Harness::with(nested);
    let edit = minted(
        &h,
        McpGrants {
            edit: vec!["main:apps/hub/inner".into()],
            ..McpGrants::default()
        },
    );
    let base = revision_of("<p>hub</p>\n");
    let write = json!({"ref": PAGE, "content": "<p>mine", "baseRevision": base});
    assert_eq!(reason(h.as_(&edit, "file.write", write)), "forbidden");
    let delete = json!({"ref": PAGE, "baseRevision": base});
    assert_eq!(reason(h.as_(&edit, "file.delete", delete)), "forbidden");
    assert_eq!(
        h.s.text("root/apps/hub/inner/data/page.html").as_deref(),
        Some("<p>hub</p>\n")
    );
    let notes = json!({"ref": NOTES, "content": "{\"n\":1}", "baseRevision": revision_of("{}")});
    assert!(h.as_(&edit, "file.write", notes).is_ok());
    let other = json!({"ref": "main:apps/hub/inner/data/new.json", "content": "{}"});
    assert!(h.as_(&edit, "file.create", other).is_ok());

    std::fs::remove_file(h.s.path.join("root/apps/hub/inner/data/page.html")).unwrap();
    for page in [PAGE, "main:apps/hub/inner/data/PAGE.html"] {
        let create = json!({"ref": page, "content": "<p>mine"});
        assert_eq!(reason(h.as_(&edit, "file.create", create)), "forbidden");
    }

    // The shell writes it: its grant is minted for no app.
    h.ok("file.create", json!({"ref": PAGE, "content": "<p>back"}));
}

/// The inner app's page, and a device given the inner app, are held to
/// the same walk: neither saves the page of the app around it.
#[test]
fn a_guest_and_a_device_of_an_app_inside_an_app_save_no_entry_above() {
    let h = Harness::with(nested);
    let (guest, _) = open_guest(&h, "main:apps/hub/inner");
    let base = revision_of("<p>hub</p>\n");
    let save = |file: &str, text: &str, base: &str| {
        tool(
            &h,
            &guest,
            "arti_save",
            json!({"app": "main:apps/hub/inner", "file": file, "text": text, "baseRevision": base}),
        )
    };
    assert_eq!(
        reason(save("data/page.html", "<p>mine", &base)),
        "forbidden"
    );
    assert!(save("data/notes.json", "{\"n\":1}", &revision_of("{}")).is_ok());

    let s = Scratch::new();
    nested(&s);
    let d = machine(&s);
    let added = shell_call(&d, "devices.add", json!({"name": "Phone"}));
    let id = added["result"]["id"].as_str().unwrap().to_owned();
    let set = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone", "apps": ["main:apps/hub/inner"]}
        ]}, "baseRevision": added["result"]["revision"]}),
    );
    assert!(set["result"].is_object(), "{set}");
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    let write = |r: &str, base: &str| {
        rpc(
            &d,
            &phone,
            "file.write",
            json!({"ref": r, "content": "{\"n\":1}", "baseRevision": base}),
        )
    };
    assert_eq!(
        write(PAGE, &base)["error"]["data"]["reason"],
        "forbidden",
        "the page around it"
    );
    assert!(write(NOTES, &revision_of("{}")).get("result").is_some());
}

/// A grant to the code of an app inside an app changes no file a folder
/// above names as its entry either, and the rest of the inner app's code
/// is its own.
#[test]
fn a_code_grant_inside_an_app_changes_no_entry_a_folder_above_names() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/hub/arti.json",
            r#"{ "arti": 2, "entry": "inner/page.html" }"#,
        );
        s.file("root/apps/hub/inner/app.html", "<p>inner</p>\n");
        s.file("root/apps/hub/inner/page.html", "<p>hub</p>\n");
    });
    let code = minted(
        &h,
        McpGrants {
            code: vec!["main:apps/hub/inner".into()],
            ..McpGrants::default()
        },
    );
    let write = |r: &str, was: &str| {
        h.as_(
            &code,
            "file.write",
            json!({"ref": r, "content": "<p>mine", "baseRevision": revision_of(was)}),
        )
    };
    assert_eq!(
        reason(write("main:apps/hub/inner/page.html", "<p>hub</p>\n")),
        "forbidden"
    );
    assert!(write("main:apps/hub/inner/app.html", "<p>inner</p>\n").is_ok());
}

/// A folder above whose manifest is ignored may be an app whose broken
/// manifest names the file: the write is refused as one the walk cannot
/// tell from such a file.
#[test]
fn a_write_under_a_manifest_that_is_ignored_above_is_refused_as_unknown() {
    let h = Harness::with(|s| {
        nested(s);
        s.file("root/apps/hub/arti.json", "{ not json");
    });
    let edit = minted(
        &h,
        McpGrants {
            edit: vec!["main:apps/hub/inner".into()],
            ..McpGrants::default()
        },
    );
    let notes = json!({"ref": NOTES, "content": "{\"n\":1}", "baseRevision": revision_of("{}")});
    let (reason, data) = h.as_(&edit, "file.write", notes).unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("entry_unknown"))
    );
}

/// A proposer is held to the walk its grant asks, and an accept judges the
/// proposal by it again: once a manifest above names the file, a write
/// proposed in the inner app's `data/` is stale (decision 50).
#[test]
fn a_proposal_in_an_app_inside_an_app_meets_the_walk_and_an_accept_meets_it_again() {
    let h = Harness::with(nested);
    let scout = minted(
        &h,
        McpGrants {
            agent: Some("scout".into()),
            propose_edit: vec!["main:apps/hub/inner".into()],
            ..McpGrants::default()
        },
    );
    let write = |r: &str, was: &str| {
        h.as_(
            &scout,
            "file.write",
            json!({"ref": r, "content": "{\"n\":2}", "baseRevision": revision_of(was)}),
        )
    };
    assert_eq!(reason(write(PAGE, "<p>hub</p>\n")), "forbidden");
    let kept = write(NOTES, "{}").unwrap();
    let id = kept["proposal"].as_str().unwrap().to_owned();
    h.s.file(
        "root/apps/hub/arti.json",
        r#"{ "arti": 2, "entry": "inner/data/notes.json" }"#,
    );
    let answer = h.ok("proposals.accept", json!({"ids": [id]}));
    assert_eq!(answer["proposals"][0]["state"], "stale", "{answer}");
    assert_eq!(answer["proposals"][0]["detail"], "level", "{answer}");
    assert_eq!(
        h.s.text("root/apps/hub/inner/data/notes.json").as_deref(),
        Some("{}")
    );
}

/// A create-only folder makes files outside every app's code: in an app's
/// `data/`, or in a folder no app holds, and never in an app outside its
/// `data/`, whether the folder was in the app when the grant was minted
/// or became an app's since.
#[test]
fn a_create_only_folder_makes_no_file_in_an_apps_code() {
    let h = Harness::with(|s| {
        s.file("root/apps/room/app.html", "<p>room</p>\n");
        s.dir("root/apps/room/notes");
        s.dir("root/apps/room/data/inbox");
        s.dir("root/lab");
    });
    let agent = minted(
        &h,
        McpGrants {
            create: vec![
                "main:apps/room/notes".into(),
                "main:apps/room/data/inbox".into(),
                "main:lab".into(),
            ],
            ..McpGrants::default()
        },
    );
    let create = |r: &str| {
        h.as_(
            &agent,
            "file.create",
            json!({"ref": r, "content": "a note\n"}),
        )
    };
    assert_eq!(reason(create("main:apps/room/notes/a.md")), "forbidden");
    assert!(create("main:apps/room/data/inbox/a.md").is_ok());
    assert!(create("main:lab/a.md").is_ok());

    h.s.file("root/lab/app.html", "<p>lab</p>\n");
    assert_eq!(reason(create("main:lab/b.md")), "forbidden");
}

/// A device's documents write and make no file in the code of a folder
/// that became an app after the grant was minted, nor in one that became
/// an agent's: in their `data/`, a document is still the device's to
/// make, and a folder whose valid manifest only names it stays open.
#[test]
fn a_device_writes_no_document_in_the_code_of_a_folder_that_became_an_app() {
    let s = Scratch::new();
    s.file("root/late/readme.md", "# late\n");
    s.dir("root/late/data");
    s.dir("root/lab/data");
    s.dir("root/named");
    let d = machine(&s);
    let added = shell_call(&d, "devices.add", json!({"name": "Phone"}));
    let id = added["result"]["id"].as_str().unwrap().to_owned();
    let set = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone", "documents": true}
        ]}, "baseRevision": added["result"]["revision"]}),
    );
    assert!(set["result"].is_object(), "{set}");
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    let call = |method: &str, params: Value| rpc(&d, &phone, method, params);
    let edit = json!({"ref": "main:late/readme.md", "content": "# mine\n", "baseRevision": revision_of("# late\n")});
    assert!(call("file.write", edit.clone()).get("result").is_some());

    s.file("root/late/app.html", "<p>late</p>\n");
    s.file(
        "root/lab/arti.json",
        r#"{ "arti": 2, "agent": { "fills": ["main:late/data"] } }"#,
    );
    s.file("root/named/arti.json", r#"{ "arti": 2, "name": "Named" }"#);
    let edit = json!({"ref": "main:late/readme.md", "content": "# again\n", "baseRevision": revision_of("# mine\n")});
    assert_eq!(
        call("file.write", edit)["error"]["data"]["reason"],
        "forbidden"
    );
    assert_eq!(
        call(
            "file.create",
            json!({"ref": "main:late/notes.md", "content": "x"})
        )["error"]["data"]["reason"],
        "forbidden"
    );
    assert!(
        call(
            "file.create",
            json!({"ref": "main:late/data/notes.md", "content": "x"})
        )
        .get("result")
        .is_some()
    );
    let create = |r: &str| call("file.create", json!({"ref": r, "content": "x"}));
    assert_eq!(
        create("main:lab/prompt.md")["error"]["data"]["reason"],
        "forbidden",
        "an agent's instructions"
    );
    assert!(create("main:lab/data/notes.md").get("result").is_some());
    assert!(create("main:named/notes.md").get("result").is_some());
}

/// The hub, with an inner app whose page is `inner/page.html`.
fn hub(s: &Scratch) {
    s.file("root/apps/hub/app.html", "<p>hub</p>\n");
    s.file("root/apps/hub/inner/app.html", "<p>inner</p>\n");
    s.file("root/apps/hub/inner/page.html", "<p>a</p>\n");
}

/// The hub's manifest, naming the inner app's page as its entry.
const HUB_NAMES_IT: &str = r#"{ "arti": 2, "entry": "inner/page.html" }"#;

/// `who`'s proposal of `<p>b</p>` over the inner app's page, by its id.
fn propose_page(h: &Harness, who: &Principal) -> String {
    let kept = h
        .as_(
            who,
            "file.write",
            json!({"ref": "main:apps/hub/inner/page.html", "content": "<p>b</p>\n", "baseRevision": revision_of("<p>a</p>\n")}),
        )
        .unwrap();
    kept["proposal"].as_str().unwrap().to_owned()
}

/// A proposal keeps the app its grant was minted for, and an accept
/// judges it by that app alone: a file the inner app's code proposed,
/// which the app around it came to name as its entry since, is the
/// inner app's code no more, and the proposal is stale. The list and a
/// read name the app (decision 50).
#[test]
fn a_proposal_of_an_inner_apps_code_is_stale_once_the_app_around_it_names_it() {
    let h = Harness::with(hub);
    let scout = minted(
        &h,
        McpGrants {
            agent: Some("scout".into()),
            propose_code: vec!["main:apps/hub/inner".into()],
            ..McpGrants::default()
        },
    );
    let id = propose_page(&h, &scout);
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(
        listed["proposals"][0]["app"], "main:apps/hub/inner",
        "{listed}"
    );
    let read = h.ok("proposals.read", json!({"id": id}));
    assert_eq!(read["app"], "main:apps/hub/inner", "{read}");
    h.s.file("root/apps/hub/arti.json", HUB_NAMES_IT);
    let answer = h.ok("proposals.accept", json!({"ids": [id]}));
    assert_eq!(answer["proposals"][0]["state"], "stale", "{answer}");
    assert_eq!(answer["proposals"][0]["detail"], "level", "{answer}");
    assert_eq!(
        h.s.text("root/apps/hub/inner/page.html").as_deref(),
        Some("<p>a</p>\n")
    );
}

/// An outer app's agent proposes its own page, which lies in an inner
/// app's folder, under the grant minted for the outer app: the outermost
/// of those whose walk finds nothing, whatever order the settings name
/// them in. It lands whether the outer app named the page before the
/// proposal or came to name it since.
#[test]
fn an_outer_apps_proposal_of_its_page_in_an_inner_apps_folder_lands() {
    let orders: [&[&str]; 2] = [
        &["main:apps/hub"],
        &["main:apps/hub/inner", "main:apps/hub"],
    ];
    for places in orders {
        for named_before in [true, false] {
            let h = Harness::with(|s| {
                hub(s);
                if named_before {
                    s.file("root/apps/hub/arti.json", HUB_NAMES_IT);
                }
            });
            let outer = minted(
                &h,
                McpGrants {
                    agent: Some("scout".into()),
                    propose_code: places.iter().map(|p| (*p).to_owned()).collect(),
                    ..McpGrants::default()
                },
            );
            let id = propose_page(&h, &outer);
            let listed = h.ok("proposals.list", json!({}));
            assert_eq!(
                listed["proposals"][0]["app"], "main:apps/hub",
                "{places:?} {named_before}: {listed}"
            );
            h.s.file("root/apps/hub/arti.json", HUB_NAMES_IT);
            let answer = h.ok("proposals.accept", json!({"ids": [id]}));
            assert_eq!(
                answer["proposals"][0]["state"], "accepted",
                "{places:?} {named_before}: {answer}"
            );
            assert_eq!(
                h.s.text("root/apps/hub/inner/page.html").as_deref(),
                Some("<p>b</p>\n")
            );
        }
    }
}

/// An app in another app's `data/` is that data too: a set that proposes
/// the outer app's edits keeps a file in the inner app's `data/` as the
/// outer app's data, whatever order the settings name the places in, and
/// an accept, which takes the apps whose `data/` holds the file, lands it.
#[test]
fn a_proposal_in_the_data_of_an_app_inside_anothers_data_is_the_outer_apps() {
    let orders: [&[&str]; 2] = [
        &["main:apps/hub"],
        &["main:apps/hub/data/inner", "main:apps/hub"],
    ];
    for places in orders {
        let h = Harness::with(|s| {
            s.file("root/apps/hub/app.html", "<p>hub</p>\n");
            s.file("root/apps/hub/data/inner/app.html", "<p>inner</p>\n");
            s.file("root/apps/hub/data/inner/data/notes.md", "a\n");
        });
        let scout = minted(
            &h,
            McpGrants {
                agent: Some("scout".into()),
                propose_edit: places.iter().map(|p| (*p).to_owned()).collect(),
                ..McpGrants::default()
            },
        );
        let kept = h
            .as_(
                &scout,
                "file.write",
                json!({"ref": "main:apps/hub/data/inner/data/notes.md", "content": "b\n", "baseRevision": revision_of("a\n")}),
            )
            .unwrap();
        let id = kept["proposal"].as_str().unwrap().to_owned();
        let listed = h.ok("proposals.list", json!({}));
        assert_eq!(
            listed["proposals"][0]["app"], "main:apps/hub",
            "{places:?}: {listed}"
        );
        let answer = h.ok("proposals.accept", json!({"ids": [id]}));
        assert_eq!(
            answer["proposals"][0]["state"], "accepted",
            "{places:?}: {answer}"
        );
        assert_eq!(
            h.s.text("root/apps/hub/data/inner/data/notes.md")
                .as_deref(),
            Some("b\n")
        );
    }
}

/// An app at its source's top: a proposal names it as the source's `.`,
/// which its record reads back, and an accept judges by it.
#[test]
fn a_proposal_of_an_app_at_its_sources_top_names_the_sources_top() {
    let s = Scratch::new();
    s.file("lab/app.html", "<p>a</p>\n");
    let d = on_fake_clock(Config {
        sources: vec![
            SourceConfig {
                id: "main".into(),
                root: s.root_path(),
            },
            SourceConfig {
                id: "lab".into(),
                root: s.path.join("lab"),
            },
        ],
        state: Some(s.path.join("state")),
        workspace: None,
    });
    let h = Harness { s, d };
    let source = "lab";
    let scout = minted(
        &h,
        McpGrants {
            agent: Some("scout".into()),
            propose_code: vec![format!("{source}:.")],
            ..McpGrants::default()
        },
    );
    let kept = h
        .as_(
            &scout,
            "file.write",
            json!({"ref": format!("{source}:app.html"), "content": "<p>b</p>\n", "baseRevision": revision_of("<p>a</p>\n")}),
        )
        .unwrap();
    let id = kept["proposal"].as_str().unwrap().to_owned();
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(
        listed["proposals"][0]["app"],
        json!(format!("{source}:.")),
        "{listed}"
    );
    let answer = h.ok("proposals.accept", json!({"ids": [id]}));
    assert_eq!(answer["proposals"][0]["state"], "accepted", "{answer}");
    assert_eq!(h.s.text("lab/app.html").as_deref(), Some("<p>b</p>\n"));
}

/// Every proposal of an app's data or code names its app: a record that
/// names none cannot be read. The file is not written, the shell is shown
/// the record among those that cannot be read, an accept or a reject by
/// the proposal's id is refused, and only a reject of the record's own id
/// takes it away.
#[test]
fn a_record_of_an_apps_code_that_names_no_app_is_only_rejected() {
    let h = Harness::with(hub);
    let scout = minted(
        &h,
        McpGrants {
            agent: Some("scout".into()),
            propose_code: vec!["main:apps/hub/inner".into()],
            ..McpGrants::default()
        },
    );
    let id = propose_page(&h, &scout);
    let folder = h.s.path.join("state/proposals/scout");
    let record = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "json"))
        .unwrap();
    let text = std::fs::read_to_string(&record).unwrap();
    let named = r#","app":"main:apps/hub/inner""#;
    assert!(text.contains(named), "{text}");
    std::fs::write(&record, text.replace(named, "")).unwrap();
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(listed["proposals"], json!([]), "{listed}");
    let unread = listed["unreadable"][0]["id"].as_str().unwrap().to_owned();
    let answer = h.ok("proposals.accept", json!({"ids": [id]}));
    assert_eq!(answer["proposals"][0]["state"], "refused", "{answer}");
    assert_eq!(answer["proposals"][0]["error"]["reason"], "internal");
    let (why, _) = h.fails("proposals.reject", json!({"ids": [id]}));
    assert_eq!(why, "internal");
    assert_eq!(
        h.s.text("root/apps/hub/inner/page.html").as_deref(),
        Some("<p>a</p>\n")
    );
    h.ok("proposals.reject", json!({"ids": [unread]}));
    let listed = h.ok("proposals.list", json!({}));
    assert_eq!(listed.get("unreadable"), None, "{listed}");
    assert!(!record.exists());
}

/// A folder whose valid manifest names an entry, there yet or not, or
/// holds an agent's card, holds code to a create-only folder: its
/// manifest's entry, made later, would load what the folder made, and an
/// agent reads its folder as instructions. Their `data/` stays open, and
/// a folder whose valid manifest only names it runs nothing, and is open.
#[test]
fn a_create_only_folder_keeps_to_the_data_of_a_folder_whose_manifest_names_an_entry_or_a_card() {
    let h = Harness::with(|s| {
        s.file(
            "root/pending/arti.json",
            r#"{ "arti": 2, "entry": "page.html" }"#,
        );
        s.file(
            "root/agents/lab/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:apps/tasks/data"] } }"#,
        );
        s.file("root/named/arti.json", r#"{ "arti": 2, "name": "Named" }"#);
        for folder in ["pending", "agents/lab", "named"] {
            s.dir(&format!("root/{folder}/drop"));
            s.dir(&format!("root/{folder}/data/drop"));
        }
    });
    let mut create = Vec::new();
    for folder in ["pending", "agents/lab", "named"] {
        create.push(format!("main:{folder}/drop"));
        create.push(format!("main:{folder}/data/drop"));
    }
    let agent = minted(
        &h,
        McpGrants {
            create,
            ..McpGrants::default()
        },
    );
    let create = |r: &str| {
        h.as_(
            &agent,
            "file.create",
            json!({"ref": r, "content": "a note\n"}),
        )
    };
    for code in ["main:pending/drop/a.md", "main:agents/lab/drop/a.md"] {
        assert_eq!(reason(create(code)), "forbidden", "{code}");
    }
    for made in [
        "main:pending/data/drop/a.md",
        "main:agents/lab/data/drop/a.md",
        "main:named/drop/a.md",
        "main:named/data/drop/a.md",
    ] {
        assert!(create(made).is_ok(), "{made}");
    }
}

/// A device's documents never replace an app's entry, though the entry is
/// a document and the folder became an app after the grant was minted:
/// neither by its own write nor by accepting what an agent proposed.
#[test]
fn a_device_replaces_no_entry_that_is_a_document_directly_or_by_an_accept() {
    let s = Scratch::new();
    s.file("root/late/page.md", "# page\n");
    let d = machine(&s);
    let added = shell_call(&d, "devices.add", json!({"name": "Phone"}));
    let id = added["result"]["id"].as_str().unwrap().to_owned();
    let set = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone", "documents": true}
        ]}, "baseRevision": added["result"]["revision"]}),
    );
    assert!(set["result"].is_object(), "{set}");
    let settings = d.device_settings(&Ctx::background());
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    s.file(
        "root/late/arti.json",
        r#"{ "arti": 2, "entry": "page.md" }"#,
    );

    let base = revision_of("# page\n");
    let write = json!({"ref": "main:late/page.md", "content": "# mine\n", "baseRevision": base});
    let refused = rpc(&d, &phone, "file.write", write);
    assert_eq!(refused["error"]["data"]["reason"], "forbidden", "{refused}");

    let scout = d
        .mint_mcp(
            &Ctx::background(),
            "x",
            &McpGrants {
                agent: Some("scout".into()),
                propose_code: vec!["main:late".into()],
                ..McpGrants::default()
            },
        )
        .unwrap();
    let kept = rpc(
        &d,
        &scout,
        "file.write",
        json!({"ref": "main:late/page.md", "content": "# theirs\n", "baseRevision": base}),
    );
    let proposal = kept["result"]["proposal"].as_str().unwrap().to_owned();
    let answer = rpc(&d, &phone, "proposals.accept", json!({"ids": [proposal]}));
    assert_eq!(
        answer["result"]["proposals"][0]["state"], "refused",
        "{answer}"
    );
    assert_eq!(s.text("root/late/page.md").as_deref(), Some("# page\n"));
}

/// A create-only folder's `data/` is the folder named `data`: another
/// spelling counts only where it opens the same folder, as a volume that
/// folds case opens it. On a volume that tells case apart, `Data/` is
/// another folder, in the app's code, which its page may load: the grant
/// makes nothing there.
#[test]
fn a_create_only_folder_takes_another_spelling_of_data_only_where_it_is_the_same_folder() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/x/arti.json",
            r#"{ "arti": 2, "entry": "page.html" }"#,
        );
        s.dir("root/apps/x/Data");
        s.dir("root/probe/a");
    });
    let folds = h.s.exists("root/probe/A");
    if !folds {
        h.s.dir("root/apps/x/data");
    }
    let agent = minted(
        &h,
        McpGrants {
            create: vec!["main:apps/x/Data".into(), "main:apps/x/data".into()],
            ..McpGrants::default()
        },
    );
    let create = |r: &str| h.as_(&agent, "file.create", json!({"ref": r, "content": "x\n"}));
    let spelled = create("main:apps/x/Data/a.md");
    if folds {
        assert!(spelled.is_ok(), "the same folder as data/: {spelled:?}");
    } else {
        assert_eq!(reason(spelled), "forbidden", "Data/ is the app's code");
        assert!(create("main:apps/x/data/a.md").is_ok());
    }
}

/// An app whose entry is there and one the core will not follow is no app
/// to every other rule, but the walk at the write cannot tell it from an
/// app: a create-only folder in its code takes no file, and the refusal
/// says the walk could not tell.
#[test]
fn a_create_only_folder_takes_nothing_in_an_app_whose_entry_the_core_will_not_follow() {
    let h = Harness::with(|s| {
        s.file("root/apps/w/app.html", "<p>");
        s.dir("root/apps/w/inbox");
    });
    let agent = minted(
        &h,
        McpGrants {
            create: vec!["main:apps/w/inbox".into()],
            ..McpGrants::default()
        },
    );
    crate::catalog::answer_forbidden(crate::testing::rel("apps/w/app.html"));
    let refused = h.as_(
        &agent,
        "file.create",
        json!({"ref": "main:apps/w/inbox/a.md", "content": "x\n"}),
    );
    crate::catalog::answer_as_the_disk();
    let Err((_, data)) = refused else {
        panic!("made: {refused:?}");
    };
    assert_eq!(data["reason"], "forbidden", "{data}");
    assert_eq!(data["detail"], "entry_unknown", "{data}");
}

/// A device's documents grant leaves out, at the mint, each folder the walk
/// at the write would keep it from: one whose valid manifest names an
/// entry not there yet, with all below it, as an app's folder; and one
/// whose entry is there and one the core will not follow, which the walk
/// cannot tell from an app. A folder left out stays out of the grant once
/// it is no app, until the device is minted again.
#[test]
fn a_device_s_documents_leave_out_what_the_walk_keeps_it_from() {
    let s = Scratch::new();
    s.file(
        "root/pending/arti.json",
        r#"{ "arti": 2, "entry": "page.html" }"#,
    );
    s.file("root/pending/today.md", "today\n");
    s.file("root/pending/data/today.md", "today\n");
    s.file("root/held/app.html", "<p>");
    s.file("root/held/today.md", "today\n");
    s.file("root/plain/today.md", "today\n");
    let d = machine(&s);
    let added = shell_call(&d, "devices.add", json!({"name": "Phone"}));
    let id = added["result"]["id"].as_str().unwrap().to_owned();
    let set = shell_call(
        &d,
        "devices.set",
        json!({"devices": {"version": 1, "on": true, "devices": [
            {"id": id, "name": "Phone", "documents": true}
        ]}, "baseRevision": added["result"]["revision"]}),
    );
    assert!(set["result"].is_object(), "{set}");
    let settings = d.device_settings(&Ctx::background());
    crate::catalog::answer_forbidden(crate::testing::rel("held/app.html"));
    let phone = d.mint_device(&Ctx::background(), &settings.devices[0]);
    crate::catalog::answer_as_the_disk();
    std::fs::remove_file(s.path.join("root/held/app.html")).unwrap();
    let write = |r: &str| {
        rpc(
            &d,
            &phone,
            "file.write",
            json!({"ref": r, "content": "t\n", "baseRevision": revision_of("today\n")}),
        )
    };
    for left in [
        "main:pending/today.md",
        "main:pending/data/today.md",
        "main:held/today.md",
    ] {
        let answer = write(left);
        assert_eq!(
            answer["error"]["data"]["reason"], "forbidden",
            "{left}: {answer}"
        );
        assert_eq!(
            answer["error"]["data"]["detail"], "not_granted",
            "{left}: {answer}"
        );
    }
    let plain = write("main:plain/today.md");
    assert!(plain.get("result").is_some(), "{plain}");
}

/// `doctor` names a folder as one whose entry is a link the core does not
/// follow exactly where the walk at the write refuses a create-only folder
/// in it for an entry it cannot tell (`spec/cli.md` §2.1), but for a
/// folder whose manifest is ignored, which it does not name.
#[test]
fn doctor_names_each_folder_whose_entry_link_refuses_a_create_below_it() {
    let shapes = [
        ("out_file", Some("OUT/outside.html"), None, true),
        ("out_none", Some("OUT/missing.html"), None, true),
        ("in_none", Some("missing.html"), None, true),
        ("self_loop", Some("app.html"), None, true),
        ("in_file", Some("real.html"), None, false),
        ("plain", None, None, false),
        ("named_out", None, Some("OUT/web"), true),
        ("named_in", None, Some("web-missing"), true),
        ("named_app", None, Some("web-real"), false),
    ];
    let h = Harness::with(|s| {
        s.file("outside.html", "<p>o</p>\n");
        s.file("web/index.html", "<p>w</p>\n");
        s.dir("root/apps/ignored/inbox");
        s.file("root/apps/ignored/arti.json", "{ not json");
        for (name, _, named, _) in shapes {
            s.dir(&format!("root/apps/{name}/inbox"));
            s.file(&format!("root/apps/{name}/real.html"), "<p>r</p>\n");
            if named.is_some() {
                s.file(
                    &format!("root/apps/{name}/arti.json"),
                    r#"{ "arti": 2, "entry": "web/index.html" }"#,
                );
            }
        }
        s.file("root/apps/named_app/web-real/index.html", "<p>i</p>\n");
        s.dir("root/apps/named_in/web-missing");
    });
    let out = |to: &str| match to.strip_prefix("OUT/") {
        Some(rest) => h.s.path.join(rest),
        None => std::path::PathBuf::from(to),
    };
    for (name, entry, named, _) in shapes {
        if let Some(to) = entry {
            h.s.symlink(&format!("root/apps/{name}/app.html"), out(to));
        }
        match named {
            Some("web-real") => h.s.symlink("root/apps/named_app/web", "web-real"),
            Some("web-missing") => {
                h.s.symlink("root/apps/named_in/web", "web-missing");
                h.s.symlink("root/apps/named_in/web-missing/index.html", "gone.html");
            }
            Some(to) => h.s.symlink(&format!("root/apps/{name}/web"), out(to)),
            None => {}
        }
    }
    h.s.symlink("root/apps/ignored/app.html", h.s.path.join("outside.html"));
    let agent = minted(
        &h,
        McpGrants {
            create: shapes
                .iter()
                .map(|(name, ..)| format!("main:apps/{name}/inbox"))
                .chain(["main:apps/ignored/inbox".to_owned()])
                .collect(),
            ..McpGrants::default()
        },
    );
    let report = crate::report::doctor(
        &Ctx::background(),
        &h.s.path.join("no-state"),
        &h.s.root_path(),
        None,
    );
    let named: Vec<String> = report.sources[0].entry_links.clone().unwrap_or_default();
    let mut expected = Vec::new();
    for (name, _, _, link) in shapes {
        let create = json!({"ref": format!("main:apps/{name}/inbox/a.md"), "content": "x"});
        let refused = match h.as_(&agent, "file.create", create) {
            Ok(_) => false,
            Err((reason, data)) => {
                assert_eq!(reason, "forbidden", "{name}");
                data["detail"] == "entry_unknown"
            }
        };
        assert_eq!(refused, link, "{name}: the walk at the write");
        if link {
            expected.push(format!("apps/{name}"));
        }
    }
    expected.sort();
    assert_eq!(named, expected, "doctor names what the walk refuses");
    let ignored = json!({"ref": "main:apps/ignored/inbox/a.md", "content": "x"});
    let (_, data) = h.as_(&agent, "file.create", ignored).unwrap_err();
    assert_eq!(data["detail"], "entry_unknown");
    assert!(!named.contains(&"apps/ignored".to_owned()));
}
