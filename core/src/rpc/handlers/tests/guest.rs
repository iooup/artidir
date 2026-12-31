//! `guest.open`, `consent.grant` and `consent.revoke`, `app.entry`,
//! `app.state`, and `artifact.reveal`.

use super::*;

#[test]
fn guest_open_places_the_csp_and_client_and_a_page_reads_only_itself() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/reports/june.html", "<!doctype html><p>June</p>");
        s.file("root/reports/july.html", "x");
    });
    let (_, opened) = open_guest(&h, "main:apps/tasks");
    let html = opened["entry"]["html"].as_str().unwrap();
    assert!(
        html.starts_with("<meta http-equiv=\"Content-Security-Policy\""),
        "no doctype: first"
    );
    assert!(html.contains("connect-src 'none'") && html.contains("<script>(function("));
    assert!(html.ends_with("<p>"), "the guest's bytes follow");
    assert_eq!(opened["entry"]["ref"], "main:apps/tasks/app.html");
    assert_eq!(opened["contract"]["kind"], "app");
    assert!(opened["instance"].as_str().unwrap().starts_with("g-"));
    let (page, opened) = open_guest(&h, "main:reports/june.html");
    assert!(
        opened["entry"]["html"]
            .as_str()
            .unwrap()
            .starts_with("<!doctype html><meta")
    );
    assert_eq!(
        opened["contract"],
        json!({"kind": "file", "entry": "main:reports/june.html"})
    );
    assert!(
        h.as_(&page, "file.read", json!({"ref": "main:reports/june.html"}))
            .is_ok()
    );
    let (why, _) = h
        .as_(&page, "file.read", json!({"ref": "main:reports/july.html"}))
        .unwrap_err();
    assert_eq!(why, "forbidden");
    let (why, _) = h.fails("guest.open", json!({"ref": "main:reports"}));
    assert_eq!(why, "unsupported", "a folder that is not an app");
}

#[test]
fn consent_to_the_exact_host_list_opens_connect_src_and_revoking_closes_it() {
    let h = Harness::with(|s| {
        s.file("root/apps/w/app.html", "<p>");
        s.file(
            "root/apps/w/arti.json",
            r#"{ "arti": 2, "network": ["api.example.com"] }"#,
        );
    });
    let inspected = h.ok("artifact.inspect", json!({"ref": "main:apps/w"}));
    assert_eq!(
        inspected["contract"]["network"],
        json!({"hosts": ["api.example.com"], "consent": "required"})
    );
    let granted = h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    assert_eq!(granted["contract"]["network"]["consent"], "granted");
    let (_, opened) = open_guest(&h, "main:apps/w");
    assert!(
        opened["entry"]["html"]
            .as_str()
            .unwrap()
            .contains("connect-src https://api.example.com wss://api.example.com;")
    );
    // A changed list needs consent again.
    h.s.file(
        "root/apps/w/arti.json",
        r#"{ "arti": 2, "network": ["api.example.com", "b.example.com"] }"#,
    );
    let changed = h.ok("artifact.inspect", json!({"ref": "main:apps/w"}));
    assert_eq!(changed["contract"]["network"]["consent"], "required");
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    let revoked = h.ok("consent.revoke", json!({"ref": "main:apps/w"}));
    assert_eq!(revoked["contract"]["network"]["consent"], "required");
    let (_, opened) = open_guest(&h, "main:apps/w");
    assert!(
        opened["entry"]["html"]
            .as_str()
            .unwrap()
            .contains("connect-src 'none'")
    );
    let (why, _) = h
        .as_(
            &Principal::mcp("c"),
            "consent.grant",
            json!({"ref": "main:apps/w"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "the shell's alone");
}

/// An app that asks for a host and a folder, in `apps/w`.
fn asks_for_a_host_and_a_folder(s: &Scratch, at: &str) {
    s.file(&format!("root/{at}/app.html"), "<p>");
    s.file(
        &format!("root/{at}/arti.json"),
        r#"{ "arti": 2, "network": ["api.example.com"], "folders": { "labs": {} } }"#,
    );
}

/// What the contract of `main:apps/w` says of its network and its folder.
fn given(h: &Harness) -> (Value, Value) {
    let contract = h.ok("artifact.inspect", json!({"ref": "main:apps/w"}))["contract"].clone();
    (
        contract["network"]["consent"].clone(),
        contract["folders"][0]["consent"].clone(),
    )
}

/// The network consent and the folder bound to an app give nothing to
/// another folder made at its Ref, and come back with the folder they
/// were given to; a yes to the new folder carries over nothing the user
/// gave the one that was there.
#[test]
fn a_folder_made_again_at_an_apps_ref_is_given_nothing_the_one_there_was_given() {
    let h = Harness::with(|s| {
        asks_for_a_host_and_a_folder(s, "apps/w");
        s.file("root/labs/a.md", "a");
    });
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    h.ok(
        "consent.bind",
        json!({"ref": "main:apps/w", "name": "labs", "folder": "main:labs"}),
    );
    assert_eq!(given(&h), (json!("granted"), json!("granted")));
    let apps = h.s.path.join("root/apps");
    std::fs::rename(apps.join("w"), apps.join("away")).unwrap();
    asks_for_a_host_and_a_folder(&h.s, "apps/w");
    assert_eq!(given(&h), (json!("required"), json!("required")));
    let (_, opened) = open_guest(&h, "main:apps/w");
    assert!(
        opened["entry"]["html"]
            .as_str()
            .unwrap()
            .contains("connect-src 'none'"),
        "the new folder's page reaches no host"
    );
    std::fs::remove_dir_all(apps.join("w")).unwrap();
    std::fs::rename(apps.join("away"), apps.join("w")).unwrap();
    assert_eq!(
        given(&h),
        (json!("granted"), json!("granted")),
        "back at its Ref, the folder has what it was given"
    );
    // A yes to another folder at the Ref starts the record over for it.
    std::fs::remove_dir_all(apps.join("w")).unwrap();
    asks_for_a_host_and_a_folder(&h.s, "apps/w");
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    assert_eq!(given(&h), (json!("granted"), json!("required")));
}

/// A record that holds no identity, as a core from before folder
/// identities wrote it (shaped as `6bb973d` did), gives nothing to the
/// folder at its Ref, whenever that folder came to be, and no read changes
/// the file. The user's yes holds, for that folder, and carries over
/// nothing the record held.
#[test]
fn a_record_that_holds_no_identity_gives_nothing_until_the_user_says_yes_again() {
    let old = r#"{ "version": 1, "consents": [{ "ref": "main:apps/w",
  "hosts": ["api.example.com"], "folders": [{ "name": "labs", "folder": "main:labs" }] }] }"#;
    let h = Harness::with(|s| {
        asks_for_a_host_and_a_folder(s, "apps/w");
        s.file("root/labs/a.md", "a");
        s.file("state/consents.json", old);
    });
    assert_eq!(given(&h), (json!("required"), json!("required")));
    let (_, opened) = open_guest(&h, "main:apps/w");
    assert!(
        opened["entry"]["html"]
            .as_str()
            .unwrap()
            .contains("connect-src 'none'"),
        "its page reaches no host"
    );
    assert_eq!(
        h.s.text("state/consents.json").unwrap(),
        old,
        "left as it is"
    );
    h.ok("consent.grant", json!({"ref": "main:apps/w"}));
    assert_eq!(
        given(&h),
        (json!("granted"), json!("required")),
        "the folder bound before is asked for again"
    );
    h.ok(
        "consent.bind",
        json!({"ref": "main:apps/w", "name": "labs", "folder": "main:labs"}),
    );
    assert_eq!(given(&h), (json!("granted"), json!("granted")));
}

/// Where the system gives no birth time for an app's folder, the user's
/// yes to it is refused, while their no is not.
#[test]
fn a_folder_the_system_gives_no_birth_time_takes_a_no_and_no_yes() {
    let old =
        r#"{ "version": 1, "consents": [{ "ref": "main:apps/w", "hosts": ["api.example.com"] }] }"#;
    let h = Harness::with(|s| {
        s.file("state/consents.json", old);
        asks_for_a_host_and_a_folder(s, "apps/w");
    });
    crate::fsroot::without_birth_times(|| {
        assert_eq!(given(&h).0, json!("required"));
        assert_eq!(h.s.text("state/consents.json").unwrap(), old);
        let (why, _) = h.fails("consent.grant", json!({"ref": "main:apps/w"}));
        assert_eq!(why, "unsupported");
        let (why, _) = h.fails(
            "consent.bind",
            json!({"ref": "main:apps/w", "name": "labs", "folder": "main:apps"}),
        );
        assert_eq!(why, "unsupported");
        h.ok(
            "consent.unbind",
            json!({"ref": "main:apps/w", "name": "labs"}),
        );
        let revoked = h.ok("consent.revoke", json!({"ref": "main:apps/w"}));
        assert_eq!(revoked["contract"]["network"]["consent"], "required");
    });
    assert!(
        !h.s.text("state/consents.json")
            .unwrap()
            .contains("api.example.com"),
        "the user's no is kept"
    );
}

#[test]
fn app_entry_places_the_client_alone_and_records_the_entry_as_seen() {
    let h = Harness::with(|s| s.file("root/apps/j/app.html", "<!doctype html>\n<p>J</p>"));
    let entry = h.ok("app.entry", json!({"ref": "main:apps/j"}));
    let html = entry["html"].as_str().unwrap();
    assert!(html.starts_with("<!doctype html><script>(function("));
    assert!(
        !html.contains("Content-Security-Policy"),
        "the MCP Apps host sets its own"
    );
    assert!(html.contains("\"host\":\"mcp\""));
    assert_eq!(entry["revision"], revision_of("<!doctype html>\n<p>J</p>"));
    let history = h.ok("history.list", json!({"ref": "main:apps/j/app.html"}));
    assert_eq!(history["entries"][0]["op"], "seen");
    h.ok("app.entry", json!({"ref": "main:apps/j"}));
    let again = h.ok("history.list", json!({"ref": "main:apps/j/app.html"}));
    assert_eq!(
        again["entries"].as_array().unwrap().len(),
        1,
        "once per revision"
    );
}

#[test]
fn app_state_lists_data_files_with_revisions_states_and_no_content() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/2026/old.json", "{ oops");
        s.file("root/apps/tasks/data/notes.md", "secret words");
        s.file(
            "root/apps/tasks/arti.json",
            r#"{ "arti": 2, "schemas": { "board.json": "schemas/board.v1.json", "lost.json": "schemas/none.json", "bad.json": "schemas/board.v1.json" } }"#,
        );
        s.file("root/apps/tasks/data/lost.json", "{}");
        s.file("root/apps/tasks/data/bad.json", "[]");
        s.file("root/apps/tasks/schemas/board.v1.json", r#"{ "type": "object", "required": ["version"], "properties": { "version": { "const": 1 } } }"#);
    });
    let state = h.ok("app.state", json!({"ref": "main:apps/tasks"}));
    assert!(!state.to_string().contains("secret"), "no content");
    assert_eq!(
        (&state["app"], &state["writable"], &state["truncated"]),
        (&json!("main:apps/tasks"), &json!(true), &json!(false))
    );
    let mut files: Vec<(String, Value)> = state["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["file"].as_str().unwrap().to_owned(), f.clone()))
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "data/2026/old.json",
            "data/bad.json",
            "data/board.json",
            "data/lost.json",
            "data/notes.md"
        ]
    );
    let file = |name: &str| &files.iter().find(|(n, _)| n == name).unwrap().1;
    assert_eq!(
        file("data/board.json"),
        &json!({"file": "data/board.json", "revision": revision_of("{ \"version\": 1 }"), "state": "valid", "writable": true})
    );
    assert_eq!(file("data/2026/old.json")["state"], "invalid_json");
    assert_eq!(file("data/notes.md")["state"], "valid");
    assert_eq!(file("data/bad.json")["state"], "schema_mismatch");
    assert_eq!(
        (
            &file("data/lost.json")["state"],
            &file("data/lost.json")["writable"]
        ),
        (&json!("valid"), &json!(false)),
        "its schema is unavailable"
    );
    let read_only = h.ok("app.state", json!({"ref": "main:apps/readonly"}));
    assert_eq!(read_only["writable"], false, "an ignored manifest");
    assert!(
        read_only["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["writable"] == false)
    );
}

/// `app.state` asks what its app is, and compiles each schema, once for
/// the whole answer, however many data files it judges; each file is still
/// judged, read in the folder the walk listed and never from the root.
#[test]
fn app_state_reads_its_app_and_compiles_each_schema_once_for_all_its_files() {
    let card = |n: usize| format!("root/apps/tasks/data/cards/{n:02}.json");
    let h = Harness::with(|s| {
        apps(s);
        s.file(
            "root/apps/tasks/arti.json",
            r#"{ "arti": 2, "schemas": { "board.json": "schemas/board.v1.json", "cards/*.json": "schemas/board.v1.json" } }"#,
        );
        for n in 0..3 {
            s.file(&card(n), "{ \"version\": 1 }");
        }
    });
    let cost = || {
        let before = (
            crate::schema::compiled(),
            crate::catalog::classified(),
            crate::fsroot::opened_from_root(),
        );
        let state = h.ok("app.state", json!({"ref": "main:apps/tasks"}));
        let after = (
            crate::schema::compiled(),
            crate::catalog::classified(),
            crate::fsroot::opened_from_root(),
        );
        (
            state,
            (after.0 - before.0, after.1 - before.1, after.2 - before.2),
        )
    };
    let (state, few) = cost();
    assert_eq!(state["files"].as_array().unwrap().len(), 4);
    for n in 3..29 {
        h.s.file(&card(n), "{ \"version\": 1 }");
    }
    h.s.file(&card(29), "{ \"version\": 2 }");
    let (state, many) = cost();
    let files = state["files"].as_array().unwrap();
    assert_eq!(files.len(), 31);
    assert_eq!(
        many, few,
        "schemas compiled, folders classified, and files opened from the root: for 31 files as for 4"
    );
    let mismatched: Vec<&str> = files
        .iter()
        .filter(|f| f["state"] == "schema_mismatch")
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(mismatched, ["data/cards/29.json"], "each file is judged");
    assert!(files.iter().all(|f| f["writable"] == true));
}

/// A prune asks what a folder is once for each answer it removes and once
/// more, and a list given to its app adds nothing: no write reads the
/// lists (`spec/capabilities.md` §5).
#[test]
fn a_prune_asks_what_a_folder_is_as_often_whatever_the_lists_given() {
    let answers = 3;
    let mut costs = Vec::new();
    for given in [true, false] {
        let h = Harness::with(|s| {
            s.file("root/apps/desk/app.html", "<p>desk</p>");
            s.file(
                "root/apps/desk/arti.json",
                r#"{"arti": 2, "outbox": {"folder": "outbox", "receipts": "receipts.json"}, "waiting": {"file": "waiting.json"}, "catalog": {"waiting": {}}}"#,
            );
            let items: Vec<Value> = (0..answers)
                .map(|i| json!({"id": format!("item-{i}"), "digest": "d1", "since": "2026-09-27T10:00:00Z", "title": "An item", "kind": "allow"}))
                .collect();
            s.file(
                "root/apps/desk/data/waiting.json",
                &json!({"version": 1, "items": items}).to_string(),
            );
        });
        if given {
            h.ok(
                "consent.catalog",
                json!({"ref": "main:apps/desk", "name": "waiting", "granted": true}),
            );
        }
        let ids: Vec<String> = (0..answers)
            .map(|i| {
                let made = h.ok(
                    "waiting.answer",
                    json!({"app": "main:apps/desk", "item": format!("item-{i}"), "digest": "d1", "allow": true}),
                );
                let file = made["ref"].as_str().unwrap().rsplit('/').next().unwrap();
                file.trim_end_matches(".json").to_owned()
            })
            .collect();
        let items: Vec<Value> = ids
            .iter()
            .map(|id| json!({"id": id, "status": "done", "at": "2026-09-28T00:01:00Z"}))
            .collect();
        h.s.file(
            "root/apps/desk/data/receipts.json",
            &json!({"version": 1, "items": items}).to_string(),
        );
        let before = crate::catalog::classified();
        let pruned = h.ok("waiting.prune", json!({"app": "main:apps/desk"}));
        assert_eq!(pruned["removed"], answers, "given: {given}");
        costs.push(crate::catalog::classified() - before);
    }
    let main = u64::try_from(answers).unwrap() + 1;
    assert_eq!(costs, [main, main], "a list given adds nothing");
}

/// `app.state` stopped at any of its steps answers that it stopped
/// (`spec/limits.md`, `GuestRequestMaxSecs`): what a stop kept it from
/// learning of a file is never told as the file's state.
#[test]
fn app_state_stopped_at_any_step_answers_that_it_stopped() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/notes.md", "notes");
        for n in 0..5 {
            s.file(
                &format!("root/apps/tasks/data/cards/{n}.json"),
                "{ \"version\": 1 }",
            );
        }
    });
    let params = json!({"ref": "main:apps/tasks"});
    let shell = Principal::shell();
    let whole = answered(&h, &Ctx::background(), &shell, "app.state", &params);
    // Each answer starts knowing nothing, so every file is judged under
    // the stop; and what a stopped answer kept is what a whole one judges.
    let stopped = stopped_at_each_step("app.state", |ctx| {
        h.d.states.forget();
        h.d.digests.forget();
        let answer = answered(&h, ctx, &shell, "app.state", &params);
        let after = answered(&h, &Ctx::background(), &shell, "app.state", &params);
        assert_eq!(after, whole, "what the answer stopped after {ctx:?} kept");
        answer
    });
    assert_eq!(stopped, whole);
    assert_eq!(whole["result"]["files"].as_array().unwrap().len(), 7);
}

/// What `app.state` shows of each file: its state and revision.
fn shown(state: &Value) -> std::collections::BTreeMap<String, (String, String)> {
    state["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let text = |key: &str| f[key].as_str().unwrap_or_default().to_owned();
            (text("file"), (text("state"), text("revision")))
        })
        .collect()
}

/// A JSON data file is judged again only when it or what judges it
/// changed: the file, the schema its app maps to it or a file that schema
/// refers to, or its app's manifest. Until then `app.state` names the
/// revision and state it judged (`spec/refs-and-storage.md` §4).
#[test]
fn app_state_judges_a_json_file_again_only_when_it_or_what_judges_it_changed() {
    let h = Harness::with(|s| {
        apps_with_a_schema_in_two_files(s);
        s.file("root/apps/tasks/data/a.json", "{ \"version\": 1 }");
    });
    let state = || {
        let before = h.d.states.computed();
        let shown = shown(&h.ok("app.state", json!({"ref": "main:apps/tasks"})));
        let states: Vec<&str> = shown.values().map(|(state, _)| state.as_str()).collect();
        let states = states.join(",");
        (shown, states, h.d.states.computed() - before)
    };
    let (first, states, judged) = state();
    assert_eq!((states.as_str(), judged), ("valid,valid", 2));
    assert_eq!(state().2, 0, "nothing changed, nothing judged again");
    assert_eq!(state().0, first);
    // The file: another size, as an editor's save may keep its time.
    let edited = "{ \"version\": 2 }\n";
    h.s.file("root/apps/tasks/data/a.json", edited);
    let (shown, states, judged) = state();
    assert_eq!((states.as_str(), judged), ("schema_mismatch,valid", 1));
    assert_eq!(shown["data/a.json"].1, revision_of(edited));
    assert_eq!(shown["data/board.json"], first["data/board.json"]);
    // The file the schema refers to, while the files stay as they are.
    h.s.file("root/apps/tasks/schemas/version.json", r#"{ "const": 2 }"#);
    let (_, states, judged) = state();
    assert_eq!((states.as_str(), judged), ("valid,schema_mismatch", 2));
    // The schema itself.
    h.s.file(
        "root/apps/tasks/schemas/board.v1.json",
        r#"{ "type": "array" }"#,
    );
    let (_, states, judged) = state();
    assert_eq!(
        (states.as_str(), judged),
        ("schema_mismatch,schema_mismatch", 2)
    );
    // The manifest, which maps no schema now, and then is ignored.
    h.s.file("root/apps/tasks/arti.json", r#"{ "arti": 2 }"#);
    let (_, states, judged) = state();
    assert_eq!((states.as_str(), judged), ("valid,valid", 2));
    h.s.file("root/apps/tasks/arti.json", "{ not json");
    let (_, states, judged) = state();
    assert_eq!((states.as_str(), judged), ("valid,valid", 2));
    assert_eq!(state().2, 0);
}

/// An edit that leaves a JSON file its inode, size, and time — written in
/// place with its time set back, where the filesystem keeps the time given
/// — is not seen by `app.state`, which names the revision it judged until
/// one of them changes. A read sees the edit, and a save on the revision
/// `app.state` named is a conflict that writes nothing
/// (`spec/refs-and-storage.md` §4).
#[test]
fn an_edit_that_keeps_a_file_s_size_and_time_is_read_and_never_saved_over() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let h = Harness::with(apps);
    let listed = || {
        shown(&h.ok("app.state", json!({"ref": "main:apps/tasks"})))["data/board.json"]
            .1
            .clone()
    };
    let before = listed();
    assert_eq!(before, revision_of("{ \"version\": 1 }"));
    let path = h.s.root_path().join("apps/tasks/data/board.json");
    let was = std::fs::metadata(&path).unwrap();
    let edited = "{ \"version\": 2 }";
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.write_all(edited.as_bytes()).unwrap();
    file.set_modified(was.modified().unwrap()).unwrap();
    drop(file);
    let now = std::fs::metadata(&path).unwrap();
    let kept =
        (now.ino(), now.len(), now.modified().ok()) == (was.ino(), was.len(), was.modified().ok());
    if kept {
        assert_eq!(listed(), before, "the revision it judged");
    } else {
        assert_eq!(
            listed(),
            revision_of(edited),
            "this filesystem moved the time"
        );
    }
    let (guest, _) = open_guest(&h, "main:apps/tasks");
    let app = |more: Value| {
        let mut arguments = json!({"app": "main:apps/tasks", "file": "data/board.json"});
        arguments
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        arguments
    };
    let read = tool(&h, &guest, "arti_read", app(json!({}))).unwrap();
    assert_eq!(read["revision"], json!(revision_of(edited)));
    let saved = tool(
        &h,
        &guest,
        "arti_save",
        app(json!({"data": {"version": 1}, "baseRevision": before})),
    );
    assert_eq!(saved.unwrap_err().0, "conflict");
    assert_eq!(
        h.s.text("root/apps/tasks/data/board.json").as_deref(),
        Some(edited)
    );
}

/// An inspection stopped at any of its steps answers that it stopped
/// (`spec/limits.md`, `GuestRequestMaxSecs`): a schema the stop kept from
/// being read, or a file it refers to, is never told as unavailable.
#[test]
fn an_inspection_stopped_at_any_step_answers_that_it_stopped() {
    let h = Harness::with(apps_with_a_schema_in_two_files);
    let reader =
        h.d.mint_mcp(
            &Ctx::background(),
            "r",
            &crate::rpc::McpGrants {
                read: vec!["main:apps".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let inspect = json!({"ref": "main:apps/tasks"});
    let tool = json!({"name": "arti_inspect", "arguments": {"ref": "main:apps/tasks"}});
    let asks = [
        (
            "artifact.inspect",
            Principal::shell(),
            "artifact.inspect",
            inspect,
        ),
        ("arti_inspect", reader, "tool.call", tool),
    ];
    for (what, who, method, params) in &asks {
        let whole = stopped_at_each_step(what, |ctx| answered(&h, ctx, who, method, params));
        assert!(
            whole["result"]
                .to_string()
                .contains(r#""schema":"main:apps/tasks/schemas/board.v1.json","state":"valid""#),
            "{what}: {whole}"
        );
    }
}

#[test]
fn app_state_answers_what_this_caller_may_save_and_never_the_entry() {
    let h = Harness::with(|s| {
        apps(s);
        s.file(
            "root/apps/e/arti.json",
            r#"{ "arti": 2, "entry": "data/index.html" }"#,
        );
        s.file("root/apps/e/data/index.html", "<p>");
        s.file("root/apps/e/data/a.json", "{}");
    });
    let shell = h.ok("app.state", json!({"ref": "main:apps/e"}));
    let entry = shell["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["file"] == "data/index.html")
        .unwrap()
        .clone();
    assert_eq!(entry["writable"], false, "never the entry");
    let ctx = Ctx::background();
    let viewer =
        h.d.mint_mcp(
            &ctx,
            "v",
            &crate::rpc::McpGrants {
                apps: vec!["main:apps/tasks".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let seen = h
        .as_(&viewer, "app.state", json!({"ref": "main:apps/tasks"}))
        .unwrap();
    assert_eq!(seen["writable"], false, "visible, not editable");
    assert_eq!(seen["files"][0]["writable"], false);
    let editor =
        h.d.mint_mcp(
            &ctx,
            "e",
            &crate::rpc::McpGrants {
                apps: vec!["main:apps/tasks".into()],
                edit: vec!["main:apps/tasks".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let edited = h
        .as_(&editor, "app.state", json!({"ref": "main:apps/tasks"}))
        .unwrap();
    assert_eq!(
        (&edited["writable"], &edited["files"][0]["writable"]),
        (&json!(true), &json!(true))
    );
    let (why, _) = h
        .as_(&viewer, "app.state", json!({"ref": "main:apps/e"}))
        .unwrap_err();
    assert_eq!(why, "forbidden", "an app it was not given");
    let (why, _) = h
        .as_(
            &Principal::guest("g"),
            "app.state",
            json!({"ref": "main:apps/tasks"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "shell and mcp only");
    let (why, _) = h.fails("app.state", json!({"ref": "main:apps/tasks/data"}));
    assert_eq!(why, "unsupported", "not an app");
}

#[test]
fn artifact_reveal_hands_the_resolved_path_to_the_host_and_replies_with_none() {
    let h = Harness::with(|s| {
        s.file("root/apps/tasks/app.html", "<p>");
        s.symlink("root/notes/link.md", "../apps/tasks/app.html");
    });
    let (why, _) = h.fails("artifact.reveal", json!({"ref": "main:apps/tasks"}));
    assert_eq!(
        why, "unsupported",
        "a core the host gave no way to ask the system"
    );
    /// What the host was asked to show: each path, and the application.
    type Asked = Vec<(std::path::PathBuf, Option<String>)>;
    let asked: Arc<std::sync::Mutex<Asked>> = Arc::default();
    let seen = Arc::clone(&asked);
    let h = Harness {
        d: h.d.with_reveal(move |path, app| {
            seen.lock()
                .unwrap()
                .push((path.to_owned(), app.map(str::to_owned)));
            Ok(())
        }),
        s: h.s,
    };
    let root = h.s.root_path();
    assert_eq!(
        h.ok("artifact.reveal", json!({"ref": "main:apps/tasks"})),
        json!({})
    );
    h.ok(
        "artifact.reveal",
        json!({"ref": "main:apps/tasks", "app": "com.apple.Terminal"}),
    );
    // What a symlink inside the root reaches, as every read opens it.
    h.ok("artifact.reveal", json!({"ref": "main:notes/link.md"}));
    h.ok("artifact.reveal", json!({"ref": "main:."}));
    assert_eq!(
        *asked.lock().unwrap(),
        vec![
            (root.join("apps/tasks"), None),
            (
                root.join("apps/tasks"),
                Some("com.apple.Terminal".to_owned())
            ),
            (root.join("apps/tasks/app.html"), None),
            (root.clone(), None),
        ]
    );
    let (why, data) = h.fails(
        "artifact.reveal",
        json!({"ref": "main:apps/tasks", "app": "-a /bin/sh"}),
    );
    assert_eq!(
        (why.as_str(), data["pointer"].as_str()),
        ("invalid_params", Some("/app"))
    );
    assert_eq!(
        h.fails("artifact.reveal", json!({"ref": "main:no/such"})).0,
        "not_found"
    );
    let (why, _) = h
        .as_(
            &Principal::mcp("c"),
            "artifact.reveal",
            json!({"ref": "main:apps/tasks"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "the shell's alone");
    assert_eq!(
        asked.lock().unwrap().len(),
        4,
        "nothing asked of the system after a refusal"
    );
    let failing = Harness::new();
    let failing = Harness {
        d: failing
            .d
            .with_reveal(|_, _| Err(std::io::Error::other("no such app"))),
        s: failing.s,
    };
    let (why, data) = failing.fails("artifact.reveal", json!({"ref": "main:."}));
    assert_eq!(why, "unsupported");
    assert!(!data.to_string().contains('/'), "no path in the error");
}

/// What the storage layer in `html` was composed with (`spec/rendering.md`
/// §2).
fn composed(html: &str) -> Value {
    let start = html.find("({\"files\":").expect("the layer") + 1;
    let end = start + html[start..].find(");</script>").unwrap();
    serde_json::from_str(&html[start..end]).unwrap()
}

#[test]
fn an_entry_that_uses_web_storage_gets_the_layer_after_the_client_with_its_key_files() {
    let page = "<!doctype html><script>localStorage.getItem('theme')</script>";
    let json = r#"{"a": 1.0, "big": 12345678901234567890}"#;
    let h = Harness::with(|s| {
        s.file("root/apps/tool/app.html", page);
        s.file(
            "root/apps/tool/data/storage/theme.txt",
            "dark</script>\u{2028}",
        );
        s.file("root/apps/tool/data/storage/todos.json", json);
        s.file("root/apps/tool/data/storage/notes.md", "not a key");
        s.file("root/apps/tool/data/storage/sub/a.txt", "too deep");
        s.file("root/apps/tool/data/board.json", "{}");
        s.file("root/secret.txt", "elsewhere");
        s.symlink(
            "root/apps/tool/data/storage/out.txt",
            "../../../../secret.txt",
        );
        s.symlink("root/apps/tool/data/storage/in.txt", "theme.txt");
        s.file(
            "root/apps/plain/app.html",
            "<!doctype html><p>no storage</p>",
        );
    });
    let (_, opened) = open_guest(&h, "main:apps/tool");
    let html = opened["entry"]["html"].as_str().unwrap();
    let csp = html.find("Content-Security-Policy").unwrap();
    let client = html.find("\"host\":\"desktop\"").unwrap();
    let layer = html.find("({\"files\":").unwrap();
    let own = html.find("<script>localStorage").unwrap();
    assert!(
        csp < client && client < layer && layer < own,
        "policy, client, layer, page"
    );
    assert!(
        !html[layer..own].contains("</script>\u{2028}") && !html[layer..own].contains('\u{2028}'),
        "no value closes the element"
    );
    let config = composed(html);
    let files: Vec<&str> = config["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(
        files,
        ["data/storage/theme.txt", "data/storage/todos.json"],
        "key files alone, never through a link"
    );
    assert_eq!(config["files"][0]["text"], "dark</script>\u{2028}");
    assert_eq!(config["files"][1]["text"], json, "the exact text");
    assert_eq!(config["files"][1]["revision"], revision_of(json));
    assert!(config["files"][1]["modified"].as_u64().unwrap() > 0);
    assert_eq!(config["read"], true);
    assert_eq!(config["page"], false);
    assert_eq!(config["truncated"], false);
    assert_eq!(config["limits"]["StorageMaxBytes"], 5 * 1024 * 1024);
    assert_eq!(config["limits"]["StorageMaxKeys"], 1000);
    // An entry that names neither store carries no layer.
    let (_, plain) = open_guest(&h, "main:apps/plain");
    assert!(
        !plain["entry"]["html"]
            .as_str()
            .unwrap()
            .contains("({\"files\":")
    );
    // app.entry composes the same values for an MCP Apps host, under the
    // reader's own grants.
    let entry = h.ok("app.entry", json!({"ref": "main:apps/tool"}));
    assert_eq!(
        composed(entry["html"].as_str().unwrap())["files"],
        config["files"]
    );
    let agent = mcp(&h, &["main:apps/tool"]);
    let viewed = h
        .as_(&agent, "app.entry", json!({"ref": "main:apps/tool"}))
        .unwrap();
    let html = viewed["html"].as_str().unwrap();
    assert!(html.find("\"host\":\"mcp\"").unwrap() < html.find("({\"files\":").unwrap());
    assert_eq!(composed(html)["files"], config["files"]);
}

fn mcp(h: &Harness, apps: &[&str]) -> Principal {
    h.d.mint_mcp(
        &Ctx::background(),
        "c",
        &crate::rpc::McpGrants {
            apps: apps.iter().map(|a| (*a).to_owned()).collect(),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn a_store_the_reader_cannot_read_is_empty_and_saves_nothing_and_a_lone_page_has_none() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/linked/app.html",
            "<script>sessionStorage.x = 1</script>",
        );
        s.file("root/shared/storage/theme.txt", "theirs");
        s.symlink("root/apps/linked/data", "../../shared");
        s.file(
            "root/apps/empty/app.html",
            "<script>localStorage.x = 1</script>",
        );
        s.file(
            "root/pages/tool.html",
            "<script>localStorage.x = 1</script>",
        );
    });
    let (_, opened) = open_guest(&h, "main:apps/linked");
    let config = composed(opened["entry"]["html"].as_str().unwrap());
    assert_eq!(
        config["files"],
        json!([]),
        "a data/ that links out is not read"
    );
    assert_eq!(config["read"], false);
    // No data/storage/ yet: an empty store that saves.
    let (_, opened) = open_guest(&h, "main:apps/empty");
    let config = composed(opened["entry"]["html"].as_str().unwrap());
    assert_eq!(
        (config["files"].clone(), config["read"].clone()),
        (json!([]), json!(true))
    );
    // A lone page has no data/.
    let (_, opened) = open_guest(&h, "main:pages/tool.html");
    let config = composed(opened["entry"]["html"].as_str().unwrap());
    assert_eq!(config["read"], false);
    assert_eq!(config["page"], true);
}

#[test]
fn the_core_reads_a_store_as_far_as_its_bounds_and_says_it_stopped() {
    let big = "x".repeat(usize::try_from(crate::limits::STORAGE_MAX_BYTES).unwrap());
    let mid = "x".repeat(usize::try_from(crate::limits::MCP_READ_MAX_BYTES).unwrap());
    let h = Harness::with(|s| {
        s.file("root/apps/many/app.html", "<script>localStorage</script>");
        for n in 0..=crate::limits::as_usize::STORAGE_MAX_KEYS {
            s.file(&format!("root/apps/many/data/storage/k{n:04}.txt"), "v");
        }
        s.file("root/apps/big/app.html", "<script>localStorage</script>");
        s.file("root/apps/big/data/storage/a.txt", "small");
        s.file("root/apps/big/data/storage/b.txt", &big);
        s.file("root/apps/big/data/storage/c.txt", "after");
        s.file("root/apps/mid/app.html", "<script>localStorage</script>");
        s.file("root/apps/mid/data/storage/a.txt", "small");
        s.file("root/apps/mid/data/storage/b.txt", &mid);
    });
    let (_, opened) = open_guest(&h, "main:apps/many");
    let config = composed(opened["entry"]["html"].as_str().unwrap());
    assert_eq!(
        config["files"].as_array().unwrap().len(),
        crate::limits::as_usize::STORAGE_MAX_KEYS
    );
    assert_eq!(config["truncated"], true);
    let (_, opened) = open_guest(&h, "main:apps/big");
    let config = composed(opened["entry"]["html"].as_str().unwrap());
    assert_eq!(
        config["files"].as_array().unwrap().len(),
        1,
        "it stops at the bound"
    );
    assert_eq!(config["truncated"], true);
    // A window's guest gets what a resource for an MCP Apps host stops
    // short of: that one carries as much as one read there does.
    let (_, opened) = open_guest(&h, "main:apps/mid");
    let config = composed(opened["entry"]["html"].as_str().unwrap());
    assert_eq!(config["files"].as_array().unwrap().len(), 2);
    assert_eq!(config["truncated"], false);
    let agent = mcp(&h, &["main:apps/mid"]);
    let viewed = h
        .as_(&agent, "app.entry", json!({"ref": "main:apps/mid"}))
        .unwrap();
    let config = composed(viewed["html"].as_str().unwrap());
    assert_eq!(config["files"].as_array().unwrap().len(), 1);
    assert_eq!(config["files"][0]["file"], "data/storage/a.txt");
    assert_eq!(config["truncated"], true);
}

#[test]
fn a_key_file_saved_as_text_keeps_its_exact_bytes_even_as_json() {
    let h = Harness::with(|s| s.file("root/apps/tool/app.html", "<script>localStorage</script>"));
    let (guest, _) = open_guest(&h, "main:apps/tool");
    let json = r#"{"a": 1.0,  "big": 12345678901234567890, "b":[ ]}"#;
    let saved = tool(
        &h,
        &guest,
        "arti_save",
        json!({"app": "main:apps/tool", "file": "data/storage/todos.json", "text": json, "baseRevision": null}),
    )
    .unwrap();
    assert_eq!(saved["revision"], revision_of(json));
    assert_eq!(
        h.s.text("root/apps/tool/data/storage/todos.json").unwrap(),
        json
    );
    let (why, _) = tool(
        &h,
        &guest,
        "arti_save",
        json!({"app": "main:apps/tool", "file": "data/storage/bad.json", "text": "{", "baseRevision": null}),
    )
    .unwrap_err();
    assert_eq!(why, "invalid_json", "the layer saves such a value as .txt");
}
