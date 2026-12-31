//! The sources: `source.list`, `source.mount`, `source.unmount`,
//! `source.setMain`, seeding, and `sources.json` read by every request.

use super::*;

#[test]
fn source_list_names_each_source_by_its_folder() {
    let h = Harness::new();
    let result = h.ok("source.list", json!({}));
    assert_eq!(
        result["sources"],
        json!([
            {"id": "main", "name": "root", "kind": "main", "available": true},
            {"id": "gone", "name": "missing", "kind": "mounted", "available": false}
        ])
    );
    assert!(
        !result.to_string().contains(h.s.path.to_str().unwrap()),
        "no native path"
    );
}

/// A settings file that holds `main:` records and does not parse cannot
/// be cleared: another folder is refused before anything changes, so no
/// record of the old folder ever names the new one's files.
#[test]
fn set_main_to_another_folder_changes_nothing_while_a_record_cannot_be_cleared() {
    for broken in ["agents.json", "consents.json", "devices.json"] {
        let s = Scratch::new();
        s.file("root/apps/w/app.html", "<p>old</p>");
        s.file("other/apps/w/app.html", "<p>new</p>");
        let d = machine(&s);
        let devices = json!({"version": 1, "on": true, "port": 7790, "devices": [
            {"id": "d-0123456789abcdef", "name": "Test phone",
                "secret": format!("sha256:{}", "0".repeat(64)),
                "apps": ["main:apps/w"], "documents": true}
        ]})
        .to_string();
        s.file("state/devices.json", &devices);
        s.file(&format!("state/{broken}"), "{ not json");
        let before: Vec<Option<String>> = ["devices.json", "agents.json", "consents.json"]
            .iter()
            .map(|name| s.text(&format!("state/{name}")))
            .collect();
        let other = s.path.join("other");
        let moved = shell_call(
            &d,
            "source.setMain",
            json!({"path": other.to_str().unwrap()}),
        );
        assert_eq!(
            moved["error"]["data"]["reason"], "unsupported",
            "{broken}: {moved}"
        );
        let read = shell_call(&d, "file.read", json!({"ref": "main:apps/w/app.html"}));
        assert_eq!(
            read["result"]["content"], "<p>old</p>",
            "{broken}: the workspace stays where it was"
        );
        let after: Vec<Option<String>> = ["devices.json", "agents.json", "consents.json"]
            .iter()
            .map(|name| s.text(&format!("state/{name}")))
            .collect();
        assert_eq!(after, before, "{broken}: no record changed");
    }
}

#[test]
fn set_main_moves_the_workspace_and_clears_what_main_refs_named() {
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<p>old</p>");
    s.file(
        "root/apps/w/arti.json",
        r#"{ "arti": 2, "network": ["api.example.com"] }"#,
    );
    s.file("other/apps/w/app.html", "<p>new</p>");
    s.file("elsewhere/notes.md", "x");
    let d = machine(&s);
    let read = |d: &Dispatcher| shell_call(d, "file.read", json!({"ref": "main:apps/w/app.html"}));
    assert_eq!(read(&d)["result"]["content"], "<p>old</p>");
    shell_call(&d, "consent.grant", json!({"ref": "main:apps/w"}));
    shell_call(
        &d,
        "access.set",
        json!({"access": {"version": 1, "apps": [{"ref": "main:apps/w", "visible": true}], "folders": [{"ref": "elsewhere:x"}]}}),
    );
    shell_call(
        &d,
        "state.set",
        json!({"state": {"version": 1, "pins": ["main:apps/w", "elsewhere:x"], "recents": ["main:apps/w"], "seen": [
            {"ref": "main:apps/w", "at": "2026-11-04T09:00:00Z"}, {"ref": "elsewhere:x", "at": "2026-11-04T08:00:00Z"},
        ]}}),
    );
    s.file(
        "state/devices.json",
        &json!({"version": 1, "on": true, "port": 7790, "reach": {"host": "mac", "port": 443}, "devices": [
            {"id": "d-0123456789abcdef", "name": "Test phone",
                "secret": format!("sha256:{}", "0".repeat(64)),
                "apps": ["main:apps/w"], "documents": true}
        ]})
        .to_string(),
    );
    let opened = shell_call(&d, "guest.open", json!({"ref": "main:apps/w"}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let other = s.path.join("other");
    let moved = shell_call(
        &d,
        "source.setMain",
        json!({"path": other.to_str().unwrap()}),
    );
    assert_eq!(
        moved["result"]["source"],
        json!({"id": "main", "name": "other", "kind": "main", "available": true})
    );
    assert_eq!(read(&d)["result"]["content"], "<p>new</p>");
    let access = shell_call(&d, "access.get", json!({}));
    assert_eq!(access["result"]["access"]["apps"], json!([]));
    assert_eq!(
        access["result"]["access"]["folders"],
        json!([{"ref": "elsewhere:x"}]),
        "only main: records"
    );
    assert!(!s.text("state/consents.json").unwrap().contains("main:"));
    let devices: Value = serde_json::from_str(&s.text("state/devices.json").unwrap()).unwrap();
    assert_eq!(
        devices,
        json!({"version": 1, "on": true, "port": 7790, "reach": {"host": "mac", "port": 443}, "devices": [
            {"id": "d-0123456789abcdef", "name": "Test phone",
                "secret": format!("sha256:{}", "0".repeat(64))}
        ]}),
        "every write each device was given: its apps and documents; how devices reach the Mac stays"
    );
    assert_eq!(
        shell_call(&d, "state.get", json!({}))["result"]["state"],
        json!({"version": 1, "pins": ["elsewhere:x"], "recents": [], "seen": [
            {"ref": "elsewhere:x", "at": "2026-11-04T08:00:00Z"},
        ]}),
        "pins, recents, and when its apps were seen too"
    );
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "file.read", "params": {"ref": "main:apps/w/app.html"}}).to_string();
    let after: Value =
        serde_json::from_str(d.call(&Ctx::background(), &guest, &request).text().unwrap()).unwrap();
    assert_eq!(
        after["error"]["data"]["reason"], "forbidden",
        "a guest of the old workspace ended"
    );
    let relative = shell_call(&d, "source.setMain", json!({"path": "relative/folder"}));
    assert_eq!(relative["error"]["data"]["reason"], "invalid_params");
    let missing = shell_call(
        &d,
        "source.setMain",
        json!({"path": s.path.join("none").to_str().unwrap()}),
    );
    assert_eq!(missing["error"]["data"]["reason"], "unavailable");
    let given = Harness::new();
    let (why, _) = given.fails(
        "source.setMain",
        json!({"path": s.root_path().to_str().unwrap()}),
    );
    assert_eq!(why, "unsupported", "given sources are the host's");
}

#[test]
fn mounting_a_picked_folder_adds_a_source_named_after_it() {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("My Notes/b.md", "mounted");
    s.file("other/My Notes/c.md", "second");
    s.file("Main/d.md", "reserved");
    s.file("Écrits 2026/e.md", "accented");
    s.file("日本/f.md", "nothing left");
    let d = machine(&s);
    let mount = |name: &str| {
        shell_call(
            &d,
            "source.mount",
            json!({"path": s.path.join(name).to_str().unwrap()}),
        )
    };
    let notes = mount("My Notes");
    assert_eq!(
        notes["result"]["source"],
        json!({"id": "my-notes", "name": "My Notes", "kind": "mounted", "available": true})
    );
    let read = |r: &str| shell_call(&d, "file.read", json!({"ref": r}));
    assert_eq!(read("my-notes:b.md")["result"]["content"], "mounted");
    assert_eq!(
        mount("My Notes")["result"]["source"]["id"],
        "my-notes",
        "the same folder once"
    );
    let ids: Vec<Value> = ["other/My Notes", "Main", "Écrits 2026", "日本"]
        .iter()
        .map(|name| mount(name)["result"]["source"]["id"].clone())
        .collect();
    assert_eq!(
        ids,
        [
            json!("my-notes-2"),
            json!("main-2"),
            json!("crits-2026"),
            json!("folder")
        ]
    );
    assert_eq!(read("my-notes-2:c.md")["result"]["content"], "second");
    let listed = shell_call(&d, "source.list", json!({}));
    assert_eq!(listed["result"]["sources"].as_array().unwrap().len(), 6);
    assert!(
        !listed.to_string().contains(s.path.to_str().unwrap()),
        "no native path"
    );
    let relative = shell_call(&d, "source.mount", json!({"path": "relative/folder"}));
    assert_eq!(relative["error"]["data"]["reason"], "invalid_params");
    assert_eq!(mount("none")["error"]["data"]["reason"], "unavailable");
    let given = Harness::new();
    let (why, _) = given.fails(
        "source.mount",
        json!({"path": s.path.join("Main").to_str().unwrap()}),
    );
    assert_eq!(why, "unsupported", "given sources are the host's");
    let (why, _) = given
        .as_(
            &Principal::mcp("c"),
            "source.mount",
            json!({"path": s.path.join("Main").to_str().unwrap()}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "the shell's alone");
}

#[test]
fn a_long_folder_name_makes_an_id_that_fits() {
    let s = Scratch::new();
    let long = "a".repeat(40);
    s.file(&format!("{long}/x.md"), "x");
    s.file(&format!("second/{long}/x.md"), "x");
    let d = machine(&s);
    let mount = |path: &std::path::Path| {
        shell_call(&d, "source.mount", json!({"path": path.to_str().unwrap()}))["result"]["source"]
            ["id"]
            .clone()
    };
    assert_eq!(mount(&s.path.join(&long)), json!("a".repeat(32)));
    assert_eq!(
        mount(&s.path.join("second").join(&long)),
        json!(format!("{}-2", "a".repeat(30)))
    );
}

/// `spec/api.md` §4: `source.changed` goes to the shell alone, with the
/// list `source.list` gives, each time the list changes; a call that
/// changes nothing sends nothing.
#[test]
fn the_shell_hears_each_change_of_the_sources_and_no_one_else_does() {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("disk/b.md", "disk");
    let d = machine(&s);
    let shell = d.notifications(&Principal::shell());
    let other = d.notifications(&Principal::mcp("client"));
    let heard = || -> Value {
        let notification = shell.try_recv().expect("the shell hears of the change");
        let value: Value = serde_json::from_str(notification.text()).unwrap();
        assert_eq!(value["method"], "source.changed");
        value["params"]["sources"].clone()
    };
    let listed = || shell_call(&d, "source.list", json!({}))["result"]["sources"].clone();
    shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    let mounted = heard();
    assert_eq!(mounted, listed(), "the list source.list gives");
    assert!(
        mounted
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "disk")
    );
    assert!(
        shell.try_recv().is_err(),
        "once per change; listing changes nothing"
    );
    shell_call(&d, "source.unmount", json!({"id": "disk"}));
    let unmounted = heard();
    assert_eq!(unmounted, listed());
    assert!(
        unmounted
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["id"] != "disk")
    );
    assert!(other.try_recv().is_err(), "no other principal hears it");
}

/// A guest's tool call, as the desktop host forwards it.
fn guest_tool(d: &Dispatcher, guest: &Principal, name: &str, arguments: Value) -> Value {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tool.call",
        "params": {"name": name, "arguments": arguments}})
    .to_string();
    serde_json::from_str(d.call(&Ctx::background(), guest, &request).text().unwrap()).unwrap()
}

/// Mounting writes the sources file in machine state; a system that refuses
/// it answers `unavailable` with why, as every settings file does, and
/// never `internal`.
#[test]
fn a_sources_file_the_system_refuses_is_unavailable() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.file("root/notes/n.md", "mine");
    s.file("disk/a.md", "a");
    let d = machine(&s);
    let state = s.path.join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o555)).unwrap();
    let refused = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755)).unwrap();
    let data = &refused["error"]["data"];
    assert_eq!(
        (&data["reason"], &data["detail"]),
        (&json!("unavailable"), &json!("denied")),
        "{refused}"
    );
    assert!(data.get("ref").is_none(), "machine state has no Ref");
}

#[test]
fn unmounting_a_folder_ends_what_a_guest_elsewhere_was_bound_to_in_it() {
    let s = Scratch::new();
    s.file("root/apps/desk/app.html", "<p>");
    s.file(
        "root/apps/desk/arti.json",
        r#"{ "arti": 2, "folders": { "labs": {}, "notes": {} } }"#,
    );
    s.file("root/notes/n.md", "mine");
    s.file("disk/labs/a.md", "first");
    s.file("second/disk/labs/a.md", "second");
    let d = machine(&s);
    let mount = |folder: &str| {
        shell_call(
            &d,
            "source.mount",
            json!({"path": s.path.join(folder).to_str().unwrap()}),
        )
    };
    assert_eq!(mount("disk")["result"]["source"]["id"], "disk");
    let desk = "main:apps/desk";
    shell_call(
        &d,
        "consent.bind",
        json!({"ref": desk, "name": "labs", "folder": "disk:labs"}),
    );
    shell_call(
        &d,
        "consent.bind",
        json!({"ref": desk, "name": "notes", "folder": "main:notes"}),
    );
    let opened = shell_call(&d, "guest.open", json!({"ref": desk}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let read = |folder: &str, file: &str| {
        guest_tool(
            &d,
            &guest,
            "arti_read",
            json!({"app": desk, "folder": folder, "file": file}),
        )
    };
    assert_eq!(read("labs", "a.md")["result"]["content"], "first");
    let subscribe = |dir: &str| {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "watch.subscribe",
            "params": {"dir": dir}})
        .to_string();
        let reply: Value =
            serde_json::from_str(d.call(&Ctx::background(), &guest, &request).text().unwrap())
                .unwrap();
        reply["result"]["subscription"].as_str().unwrap().to_owned()
    };
    let (in_disk, in_notes) = (subscribe("disk:labs"), subscribe("main:notes"));

    shell_call(&d, "source.unmount", json!({"id": "disk"}));
    assert_eq!(read("labs", "a.md")["error"]["data"]["reason"], "forbidden");
    assert!(
        !d.watch.unsubscribe(&guest, &in_disk),
        "its watch in the folder taken away ended with the grant"
    );
    assert!(
        d.watch.unsubscribe(&guest, &in_notes),
        "its watch elsewhere goes on"
    );
    assert_eq!(
        read("notes", "n.md")["result"]["content"],
        "mine",
        "what it holds elsewhere stays"
    );
    assert!(!s.text("state/consents.json").unwrap().contains("disk:"));

    // Another folder takes the id: neither the open guest nor a new one
    // reads it.
    assert_eq!(mount("second/disk")["result"]["source"]["id"], "disk");
    assert_eq!(read("labs", "a.md")["error"]["data"]["reason"], "forbidden");
    let again = shell_call(&d, "guest.open", json!({"ref": desk}));
    assert_eq!(
        again["result"]["contract"]["folders"],
        json!([
            {"name": "labs", "consent": "required"},
            {"name": "notes", "consent": "granted", "folder": "main:notes"}
        ])
    );
    let fresh = Principal::guest(again["result"]["instance"].as_str().unwrap());
    let unbound = guest_tool(
        &d,
        &fresh,
        "arti_read",
        json!({"app": desk, "folder": "labs", "file": "a.md"}),
    );
    assert_eq!(unbound["error"]["data"]["reason"], "forbidden");
}

#[test]
fn choosing_another_workspace_ends_what_a_guest_elsewhere_was_bound_to_in_the_old_one() {
    let s = Scratch::new();
    s.file("root/notes/n.md", "old");
    s.file("next/notes/n.md", "new");
    s.file("disk/apps/desk/app.html", "<p>");
    s.file(
        "disk/apps/desk/arti.json",
        r#"{ "arti": 2, "folders": { "notes": {} } }"#,
    );
    s.file("disk/apps/desk/data/own.json", "{}");
    let d = machine(&s);
    shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    let desk = "disk:apps/desk";
    shell_call(
        &d,
        "consent.bind",
        json!({"ref": desk, "name": "notes", "folder": "main:notes"}),
    );
    let opened = shell_call(&d, "guest.open", json!({"ref": desk}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let bound = json!({"app": desk, "folder": "notes", "file": "n.md"});
    assert_eq!(
        guest_tool(&d, &guest, "arti_read", bound.clone())["result"]["content"],
        "old"
    );

    shell_call(
        &d,
        "source.setMain",
        json!({"path": s.path.join("next").to_str().unwrap()}),
    );
    assert_eq!(
        guest_tool(&d, &guest, "arti_read", bound)["error"]["data"]["reason"],
        "forbidden",
        "the same Ref names another file now"
    );
    let own = json!({"app": desk, "file": "data/own.json"});
    assert_eq!(
        guest_tool(&d, &guest, "arti_read", own)["result"]["encoding"],
        "json",
        "its own source did not change"
    );
    assert!(!s.text("state/consents.json").unwrap().contains("main:"));
}

#[test]
fn a_list_given_to_a_page_stays_through_another_folder_going_and_gives_nothing_while_main_is_another()
 {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("next/a.md", "next");
    s.file("disk/apps/room/app.html", "<p>");
    s.file(
        "disk/apps/room/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    s.file("other/a.md", "other");
    let d = machine(&s);
    for folder in ["disk", "other"] {
        shell_call(
            &d,
            "source.mount",
            json!({"path": s.path.join(folder).to_str().unwrap()}),
        );
    }
    let room = "disk:apps/room";
    let given = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": room, "name": "waiting", "granted": true}),
    );
    assert_eq!(
        given["result"]["contract"]["catalog"],
        json!([{"name": "waiting", "consent": "granted"}])
    );
    let consent = |d: &Dispatcher| {
        shell_call(d, "artifact.inspect", json!({"ref": room}))["result"]["contract"]["catalog"][0]
            ["consent"]
            .clone()
    };

    let opened = shell_call(&d, "guest.open", json!({"ref": room}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let read = |d: &Dispatcher| guest_tool(d, &guest, "arti_waiting", json!({"app": room}));
    assert_eq!(read(&d)["result"]["apps"], json!([]));

    // A record that gives only a list is a record: another folder going
    // leaves it.
    shell_call(&d, "source.unmount", json!({"id": "other"}));
    assert_eq!(consent(&d), "granted");
    assert_eq!(read(&d)["result"]["apps"], json!([]));

    // The list reads `main:apps`: another workspace is not what the user
    // gave, so it gives nothing there, wherever the app is.
    let set_main = |folder: &std::path::Path| {
        shell_call(
            &d,
            "source.setMain",
            json!({"path": folder.to_str().unwrap()}),
        )
    };
    set_main(&s.path.join("next"));
    assert_eq!(consent(&d), "required");
    assert_eq!(
        read(&d)["error"]["data"]["reason"],
        "forbidden",
        "the page open in the mounted folder reads it no more"
    );
    // Back in the workspace it was given for, the same app's folder is
    // given what the user gave.
    set_main(&s.root_path());
    assert_eq!(consent(&d), "granted");
    let listed = read(&d)["result"]["apps"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(
        listed[0]["app"], "main:apps/morning-paper",
        "the example seeded as the folder was chosen, which may ask"
    );
    assert_eq!(listed[0]["items"], json!([]));
}

/// A list is given for the folder `main` is: while `main` is another,
/// however it came to change — another program's `sources.json`, or a
/// `source.setMain` whose clearing failed after the swap — the record
/// gives nothing, and the page open in a mounted folder reads no other
/// workspace's list.
#[test]
fn a_list_given_for_one_workspace_gives_nothing_while_main_is_another() {
    let s = Scratch::new();
    let asks = r#"{ "arti": 2, "waiting": { "file": "waiting.json" } }"#;
    let one = |title: &str| {
        format!(
            r#"{{ "version": 1, "items": [{{ "id": "q", "digest": "v1", "since": "2026-12-19T10:00:00Z", "title": "{title}", "kind": "see" }}] }}"#
        )
    };
    s.file("root/apps/alpha/app.html", "<p>");
    s.file("root/apps/alpha/arti.json", asks);
    s.file("root/apps/alpha/data/waiting.json", &one("in the first"));
    s.file("next/apps/beta/app.html", "<p>");
    s.file("next/apps/beta/arti.json", asks);
    s.file("next/apps/beta/data/waiting.json", &one("in the next"));
    s.file("disk/apps/room/app.html", "<p>");
    s.file(
        "disk/apps/room/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let d = machine(&s);
    shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    let room = "disk:apps/room";
    shell_call(
        &d,
        "consent.catalog",
        json!({"ref": room, "name": "waiting", "granted": true}),
    );
    let opened = shell_call(&d, "guest.open", json!({"ref": room}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let read = |d: &Dispatcher| guest_tool(d, &guest, "arti_waiting", json!({"app": room}));
    let consent = |d: &Dispatcher| {
        shell_call(d, "artifact.inspect", json!({"ref": room}))["result"]["contract"]["catalog"][0]
            ["consent"]
            .clone()
    };
    assert_eq!(read(&d)["result"]["apps"][0]["app"], "main:apps/alpha");

    // The swap alone, with no clearing after it.
    d.set_main(&Ctx::background(), &s.path.join("next"))
        .unwrap();
    assert!(
        s.text("state/consents.json").unwrap().contains("waiting"),
        "the record is still there"
    );
    let moved = read(&d);
    assert_eq!(moved["error"]["data"]["reason"], "forbidden", "{moved}");
    assert!(!moved.to_string().contains("in the next"));
    assert_eq!(consent(&d), "required");

    // Back in the folder it was given for, it gives what the user gave.
    d.set_main(&Ctx::background(), &s.root_path()).unwrap();
    assert_eq!(read(&d)["result"]["apps"][0]["app"], "main:apps/alpha");
    assert_eq!(consent(&d), "granted");
}

#[test]
fn a_list_given_in_a_mounted_folder_gives_nothing_while_its_source_is_another() {
    let s = Scratch::new();
    s.file("root/apps/alpha/app.html", "<p>");
    s.file(
        "root/apps/alpha/arti.json",
        r#"{ "arti": 2, "waiting": { "file": "waiting.json" } }"#,
    );
    s.file(
        "root/apps/alpha/data/waiting.json",
        r#"{ "version": 1, "items": [{ "id": "q", "digest": "v1", "since": "2026-12-19T10:00:00Z", "title": "a question", "kind": "see" }] }"#,
    );
    for folder in ["disk", "other"] {
        s.file(&format!("{folder}/apps/room/app.html"), "<p>");
        s.file(
            &format!("{folder}/apps/room/arti.json"),
            r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
        );
    }
    let d = machine(&s);
    shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    let room = "disk:apps/room";
    shell_call(
        &d,
        "consent.catalog",
        json!({"ref": room, "name": "waiting", "granted": true}),
    );
    // A guest open while its source was another folder holds nothing
    // there: each read is a new page's.
    let read = |d: &Dispatcher| {
        let opened = shell_call(d, "guest.open", json!({"ref": room}));
        let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
        guest_tool(d, &guest, "arti_waiting", json!({"app": room}))
    };
    let consent = |d: &Dispatcher| {
        shell_call(d, "artifact.inspect", json!({"ref": room}))["result"]["contract"]["catalog"][0]
            ["consent"]
            .clone()
    };
    assert_eq!(read(&d)["result"]["apps"][0]["app"], "main:apps/alpha");
    let sources = |folder: &str| {
        json!({
            "version": 0,
            "sources": [{ "id": "disk", "root": s.path.join(folder) }],
        })
        .to_string()
    };
    // Another program names another folder `disk`, as an unmount whose
    // clearing failed, and a mount under the same id, would.
    s.file("state/sources.json", &sources("other"));
    let moved = read(&d);
    assert_eq!(moved["error"]["data"]["reason"], "forbidden", "{moved}");
    assert_eq!(consent(&d), "required");
    // Back in the folder it was given for, it gives what the user gave.
    s.file("state/sources.json", &sources("disk"));
    let back = read(&d);
    assert_eq!(
        back["result"]["apps"][0]["app"], "main:apps/alpha",
        "{back}"
    );
    assert_eq!(consent(&d), "granted");
}

#[test]
fn unmounting_a_folder_forgets_what_its_refs_named() {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("disk/apps/w/app.html", "<p>");
    s.file(
        "disk/apps/w/arti.json",
        r#"{ "arti": 2, "network": ["api.example.com"] }"#,
    );
    let d = machine(&s);
    let mounted = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    assert_eq!(mounted["result"]["source"]["id"], "disk");
    shell_call(&d, "consent.grant", json!({"ref": "disk:apps/w"}));
    shell_call(
        &d,
        "access.set",
        json!({"access": {"version": 1, "apps": [{"ref": "disk:apps/w", "visible": true}], "folders": [{"ref": "main:notes"}],
            "named": {"scout": {"apps": [{"ref": "disk:apps/w", "edit": "propose"}, {"ref": "main:apps/b", "edit": true}],
                "folders": [{"ref": "disk:notes"}, {"ref": "main:notes"}]}}}}),
    );
    shell_call(
        &d,
        "state.set",
        json!({"state": {"version": 1, "pins": ["disk:apps/w", "main:apps/b"], "recents": ["disk:apps/w"], "seen": [
            {"ref": "disk:apps/w", "at": "2026-11-04T09:00:00Z"}, {"ref": "main:apps/b", "at": "2026-11-04T08:00:00Z"},
        ], "layout": [
            {"ref": "disk:apps/w"}, {"group": "Labs", "apps": ["disk:apps/x", "main:apps/b"]},
            {"group": "Far", "apps": ["disk:apps/y"]}, {"ref": "main:apps/c"},
        ]}}),
    );
    let opened = shell_call(&d, "guest.open", json!({"ref": "disk:apps/w"}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let gone = shell_call(&d, "source.unmount", json!({"id": "disk"}));
    assert_eq!(gone["result"], json!({}));
    let read = shell_call(&d, "file.read", json!({"ref": "disk:apps/w/app.html"}));
    assert_eq!(read["error"]["data"]["reason"], "invalid_ref");
    let access = shell_call(&d, "access.get", json!({}));
    assert_eq!(access["result"]["access"]["apps"], json!([]));
    assert_eq!(
        access["result"]["access"]["folders"],
        json!([{"ref": "main:notes"}])
    );
    assert_eq!(
        access["result"]["access"]["named"],
        json!({"scout": {"apps": [{"ref": "main:apps/b", "edit": true}], "folders": [{"ref": "main:notes"}]}}),
        "an agent's set forgets the folder's Refs too"
    );
    assert!(!s.text("state/consents.json").unwrap().contains("disk:"));
    assert_eq!(
        shell_call(&d, "state.get", json!({}))["result"]["state"],
        json!({"version": 1, "pins": ["main:apps/b"], "recents": [], "seen": [
            {"ref": "main:apps/b", "at": "2026-11-04T08:00:00Z"},
        ], "layout": [
            {"group": "Labs", "apps": ["main:apps/b"]}, {"ref": "main:apps/c"},
        ]}),
        "when its apps were seen goes, and a group left with none of its apps goes too"
    );
    let request =
        json!({"jsonrpc": "2.0", "id": 1, "method": "file.read", "params": {"ref": "main:a.md"}})
            .to_string();
    let after: Value =
        serde_json::from_str(d.call(&Ctx::background(), &guest, &request).text().unwrap()).unwrap();
    assert_eq!(
        after["error"]["data"]["reason"], "forbidden",
        "its guest ended"
    );
    let main = shell_call(&d, "source.unmount", json!({"id": "main"}));
    assert_eq!(
        (
            &main["error"]["data"]["reason"],
            &main["error"]["data"]["detail"]
        ),
        (&json!("forbidden"), &json!("workspace")),
        "the workspace stays"
    );
    let unknown = shell_call(&d, "source.unmount", json!({"id": "disk"}));
    assert_eq!(unknown["error"]["data"]["reason"], "not_found");
    let invalid = shell_call(&d, "source.unmount", json!({"id": "Not An Id"}));
    assert_eq!(invalid["error"]["data"]["reason"], "invalid_ref");
    let again = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    assert_eq!(again["result"]["source"]["id"], "disk");
    let consent = shell_call(&d, "artifact.inspect", json!({"ref": "disk:apps/w"}));
    assert_eq!(
        consent["result"]["contract"]["network"]["consent"], "required",
        "mounted again, it starts with no consent"
    );
}

#[test]
fn every_request_sees_a_changed_sources_json() {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("disk/b.md", "mounted");
    let d = machine(&s);
    let read = |r: &str| shell_call(&d, "file.read", json!({"ref": r}));
    assert_eq!(read("disk:b.md")["error"]["data"]["reason"], "invalid_ref");
    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [{"id": "disk", "root": s.path.join("disk")}]})
            .to_string(),
    );
    assert_eq!(read("disk:b.md")["result"]["content"], "mounted");
    assert_eq!(read("main:a.md")["result"]["content"], "main");
    let listed = shell_call(&d, "source.list", json!({}));
    assert_eq!(listed["result"]["sources"].as_array().unwrap().len(), 2);
    s.file("state/sources.json", r#"{ "version": 1, "sources": [] }"#);
    assert_eq!(
        read("disk:b.md")["error"]["data"]["reason"],
        "invalid_ref",
        "unmounted at once"
    );
}

/// A request stopped at any step while it reads `sources.json` again
/// leaves the table as it was: a mounted source is still served at once,
/// and at the next request, which reads the file as it is. A source the
/// file adds is never listed unavailable for a stop: it is in the table
/// once a request reads the file whole.
#[test]
fn a_request_stopped_while_it_reads_sources_json_keeps_every_mounted_source() {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("disk/b.md", "mounted");
    s.file("more/c.md", "more");
    let d = machine(&s);
    let entry = |id: &str| json!({"id": id, "root": s.path.join(id)});
    // Each write has a size of its own, so the file's stamp changes.
    let mut pad = String::new();
    let mut write = |ids: &[&str]| {
        pad.push(' ');
        let listed: Vec<Value> = ids.iter().map(|id| entry(id)).collect();
        s.file(
            "state/sources.json",
            &format!("{}{pad}", json!({"version": 1, "sources": listed})),
        );
    };
    let listed = |id: &str| {
        d.snapshot()
            .iter()
            .find(|source| source.id.to_string() == id)
            .map(|source| source.root.is_some())
    };
    let read =
        |r: &str| shell_call(&d, "file.read", json!({"ref": r}))["result"]["content"].clone();
    let list =
        json!({"jsonrpc": "2.0", "id": 1, "method": "source.list", "params": {}}).to_string();
    for adds in [false, true] {
        let mut passed = 0;
        loop {
            write(&["disk"]);
            assert_eq!(read("disk:b.md"), "mounted");
            write(if adds { &["disk", "more"] } else { &["disk"] });
            let ctx = Ctx::stopping_after(passed);
            let _ = d.call(&ctx, &Principal::shell(), &list);
            let at = format!("adding a source: {adds}, stopped after {passed} checks");
            assert_eq!(listed("disk"), Some(true), "{at}: at once");
            assert_ne!(listed("more"), Some(false), "{at}: never unavailable");
            assert_eq!(read("disk:b.md"), "mounted", "{at}: at the next request");
            if adds {
                assert_eq!(read("more:c.md"), "more", "{at}: at the next request");
            }
            if ctx.check().is_ok() {
                break;
            }
            passed += 1;
            assert!(passed < 1_000, "never finished");
        }
    }
}

/// Requests that read a changed `sources.json` at once end with the table
/// the file describes, and each sees the table from before the change or
/// the file's, never another.
#[test]
fn requests_that_read_sources_json_at_once_end_with_its_table() {
    let s = Scratch::new();
    s.file("disk/b.md", "mounted");
    let d = machine(&s);
    let listed = || {
        d.snapshot()
            .iter()
            .any(|source| source.id.to_string() == "disk" && source.root.is_some())
    };
    let list = || shell_call(&d, "source.list", json!({}))["result"]["sources"].clone();
    let mut pad = String::new();
    for mounted in [true, false, true, false] {
        let before = list();
        pad.push(' ');
        let sources = if mounted {
            json!([{"id": "disk", "root": s.path.join("disk")}])
        } else {
            json!([])
        };
        s.file(
            "state/sources.json",
            &format!("{}{pad}", json!({"version": 1, "sources": sources})),
        );
        let seen: Vec<Value> = std::thread::scope(|scope| {
            let lists: Vec<_> = (0..8).map(|_| scope.spawn(list)).collect();
            lists.into_iter().map(|l| l.join().unwrap()).collect()
        });
        assert_eq!(listed(), mounted, "mounted: {mounted}");
        let after = list();
        for one in &seen {
            assert!(
                *one == before || *one == after,
                "mounted: {mounted}: {one} is neither {before} nor {after}"
            );
        }
    }
}

/// A request that finds another reading `sources.json` goes on with the
/// table as it is: while one request's open of a source new to the table
/// stands still, as on a volume that does not answer, another is answered.
#[test]
fn a_request_is_answered_while_another_opens_a_source_that_stands_still() {
    let s = Scratch::new();
    s.file("root/a.md", "main");
    s.file("slow/b.md", "slow");
    let d = machine(&s);
    let read =
        |r: &str| shell_call(&d, "file.read", json!({"ref": r}))["result"]["content"].clone();
    assert_eq!(read("main:a.md"), "main");
    let slow = s.path.join("slow");
    let holding = crate::rpc::dispatch::held::hold(&slow);
    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [{"id": "slow", "root": slow}]}).to_string(),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| read("slow:b.md"));
        assert!(holding.reached(), "the first request opens the new source");
        let (answered, answer) = std::sync::mpsc::channel();
        scope.spawn(move || answered.send((read("main:a.md"), read("slow:b.md"))));
        let second = answer.recv_timeout(std::time::Duration::from_secs(10));
        drop(holding);
        let second = second.expect("a second request is answered while the open stands still");
        assert_eq!(second.0, "main", "from the table as it is");
        assert_eq!(second.1, Value::Null, "the new source is not in it yet");
        assert_eq!(first.join().unwrap(), "slow", "the first request's table");
    });
}

/// A `sources.json` that changes while a request reads it again ends in
/// the table it then describes: the next request finds another stamp.
#[test]
fn a_sources_json_that_changes_while_it_is_read_ends_in_its_table() {
    let s = Scratch::new();
    s.file("slow/b.md", "slow");
    s.file("more/c.md", "more");
    let d = machine(&s);
    let read =
        |r: &str| shell_call(&d, "file.read", json!({"ref": r}))["result"]["content"].clone();
    let slow = s.path.join("slow");
    let entry = |id: &str| json!({"id": id, "root": s.path.join(id)});
    let holding = crate::rpc::dispatch::held::hold(&slow);
    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [entry("slow")]}).to_string(),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| read("slow:b.md"));
        assert!(holding.reached(), "the first request opens the new source");
        s.file(
            "state/sources.json",
            &json!({"version": 1, "sources": [entry("slow"), entry("more")]}).to_string(),
        );
        drop(holding);
        assert_eq!(first.join().unwrap(), "slow");
    });
    assert_eq!(read("more:c.md"), "more", "the next request reads it again");
    assert_eq!(read("slow:b.md"), "slow");
}

/// The request that changes `sources.json` answers with the table the file
/// then describes, even when another request is reading it again: a mount
/// waits for that refresh, then reads the file itself.
#[test]
fn a_mount_answers_with_its_table_while_another_request_reads_the_file() {
    let s = Scratch::new();
    s.file("slow/b.md", "slow");
    s.file("disk/c.md", "disk");
    let d = machine(&s);
    let slow = s.path.join("slow");
    let holding = crate::rpc::dispatch::held::hold(&slow);
    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [{"id": "slow", "root": slow}]}).to_string(),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| shell_call(&d, "source.list", json!({})));
        assert!(holding.reached(), "the first request opens the new source");
        let mount = scope.spawn(|| {
            shell_call(
                &d,
                "source.mount",
                json!({"path": s.path.join("disk").to_str().unwrap()}),
            )
        });
        let waited = crate::rpc::dispatch::held::waited(&s.root_path());
        drop(holding);
        assert!(waited, "the mount waits for the refresh that stands still");
        let mounted = mount.join().unwrap();
        assert_eq!(
            mounted["result"]["source"],
            json!({"id": "disk", "name": "disk", "kind": "mounted", "available": true}),
            "{mounted}"
        );
        first.join().unwrap();
    });
}

#[test]
fn the_default_workspace_is_made_when_the_user_chooses_it_and_choosing_the_same_folder_clears_nothing()
 {
    let s = Scratch::new();
    let default = s.path.join("ArtidirSpace");
    let d = s.machine(default.clone());
    let listed = shell_call(&d, "source.list", json!({}));
    assert_eq!(
        listed["result"]["workspaceChosen"], false,
        "the first launch"
    );
    assert_eq!(
        listed["result"]["sources"][0]["available"], false,
        "nothing made it yet"
    );

    let chosen = shell_call(&d, "source.setMain", json!({}));
    assert_eq!(
        chosen["result"]["source"],
        json!({"id": "main", "name": "ArtidirSpace", "kind": "main", "available": true})
    );
    assert!(default.is_dir(), "made when chosen");
    assert_eq!(
        shell_call(&d, "source.list", json!({}))["result"]["workspaceChosen"],
        true
    );

    // The folder in use again: its records still name its files.
    s.file("ArtidirSpace/notes.md", "kept");
    shell_call(
        &d,
        "state.set",
        json!({"state": {"version": 1, "pins": ["main:apps/w"]}}),
    );
    shell_call(&d, "source.setMain", json!({}));
    shell_call(
        &d,
        "source.setMain",
        json!({"path": default.to_str().unwrap()}),
    );
    assert_eq!(
        shell_call(&d, "state.get", json!({}))["result"]["state"]["pins"],
        json!(["main:apps/w"])
    );
    assert_eq!(s.text("ArtidirSpace/notes.md").as_deref(), Some("kept"));

    let given = Harness::new();
    assert!(
        given.ok("source.list", json!({}))["workspaceChosen"].is_null(),
        "the host gave the sources"
    );
    assert_eq!(given.fails("source.setMain", json!({})).0, "unsupported");
}

#[test]
fn choosing_a_workspace_seeds_it_and_each_helper_start_tops_it_up_but_never_a_mounted_folder() {
    let s = Scratch::new();
    let default = s.path.join("ArtidirSpace");
    let helper = || s.machine(default.clone());
    let guide = include_bytes!("../../../../../examples/AGENTS.md");
    let d = helper();
    assert!(d.seed_workspace(&Ctx::background()).is_empty());
    assert!(
        !default.exists(),
        "nothing is made before a folder is chosen"
    );

    shell_call(&d, "source.setMain", json!({}));
    assert_eq!(std::fs::read(default.join("AGENTS.md")).unwrap(), guide);
    std::fs::remove_file(default.join("AGENTS.md")).unwrap();
    let restarted = helper();
    assert!(restarted.seed_workspace(&Ctx::background()).is_empty());
    assert!(
        !default.join("AGENTS.md").exists(),
        "what the user deleted stays deleted"
    );

    // A workspace chosen before seeding, as by an earlier version, is
    // topped up the next time the helper starts.
    s.dir("earlier");
    let earlier = s.path.join("earlier");
    s.file(
        "state/sources.json",
        &json!({"version": 1, "main": earlier}).to_string(),
    );
    assert_eq!(
        helper().seed_workspace(&Ctx::background()),
        [
            "AGENTS.md",
            "apps/tasks",
            "apps/budget",
            "apps/morning-paper",
            "apps/before-renewal",
            "apps/trade-cards",
            "apps/track-notes",
            "apps/artivaults",
            "notes",
            "artifacts"
        ]
    );
    assert!(earlier.join("AGENTS.md").exists());
    assert!(earlier.join("apps/tasks/data/board.json").exists());
    let apps = shell_call(&helper(), "catalog.apps", json!({}));
    let names: Vec<&str> = apps["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "artivaults",
            "Before It Renews",
            "Budget",
            "Morning Paper",
            "Tasks",
            "Track Notes",
            "Trade Cards"
        ],
        "the rail's apps"
    );

    s.dir("mounted");
    s.dir("other");
    shell_call(
        &restarted,
        "source.mount",
        json!({"path": s.path.join("mounted").to_str().unwrap()}),
    );
    let moved = shell_call(
        &restarted,
        "source.setMain",
        json!({"path": s.path.join("other").to_str().unwrap()}),
    );
    assert_eq!(moved["result"]["source"]["name"], "other");
    assert!(s.exists("other/AGENTS.md"), "the folder chosen is seeded");
    assert!(restarted.seed_workspace(&Ctx::background()).is_empty());
    assert!(s.names("mounted").is_empty(), "never a mounted folder");

    // A seeds.json that does not parse seeds nothing and holds nothing up.
    s.file("state/seeds.json", "{ not json");
    s.dir("third");
    let third = shell_call(
        &restarted,
        "source.setMain",
        json!({"path": s.path.join("third").to_str().unwrap()}),
    );
    assert_eq!(third["result"]["source"]["name"], "third");
    assert!(s.names("third").is_empty());
    assert_eq!(s.text("state/seeds.json").as_deref(), Some("{ not json"));

    let given = Harness::new();
    assert!(given.d.seed_workspace(&Ctx::background()).is_empty());
    assert!(
        !given.s.exists("root/AGENTS.md"),
        "given sources are the host's"
    );
}

/// A list is taken back at a Ref where no app is: what the record holds
/// under it goes, in any spelling of the Ref a folder may treat as the
/// same, and there is no contract to give.
#[test]
fn a_list_is_taken_back_at_a_ref_where_no_app_is() {
    let s = Scratch::new();
    s.file("root/apps/room/app.html", "<p>");
    s.file(
        "root/apps/room/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let d = machine(&s);
    shell_call(
        &d,
        "consent.catalog",
        json!({"ref": "main:apps/room", "name": "waiting", "granted": true}),
    );
    assert!(s.text("state/consents.json").unwrap().contains("waiting"));
    std::fs::remove_dir_all(s.path.join("root/apps/room")).unwrap();
    let taken = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": "main:apps/ROOM", "name": "waiting", "granted": false}),
    );
    assert_eq!(taken["result"], json!({}), "{taken}");
    assert!(!s.text("state/consents.json").unwrap().contains("waiting"));
}

/// A list is given only while the folder at its Ref is the one the user
/// gave it to: an app made again there, by any program, is another
/// folder, and is asked again; the app given it keeps it.
#[test]
fn a_list_is_given_only_to_the_folder_it_was_given_to() {
    let s = Scratch::new();
    let app = |at: &str| {
        s.file(&format!("root/{at}/app.html"), "<p>");
        s.file(
            &format!("root/{at}/arti.json"),
            r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
        );
    };
    app("apps/room");
    let d = machine(&s);
    let consent = || {
        shell_call(&d, "artifact.inspect", json!({"ref": "main:apps/room"}))["result"]["contract"]
            ["catalog"][0]
            .clone()
    };
    shell_call(
        &d,
        "consent.catalog",
        json!({"ref": "main:apps/room", "name": "waiting", "granted": true}),
    );
    assert_eq!(consent()["consent"], "granted");
    std::fs::remove_dir_all(s.path.join("root/apps/room")).unwrap();
    app("apps/room");
    assert_eq!(consent(), json!({"name": "waiting", "consent": "required"}));
}

/// Where the system gives no birth time for an app's folder, the core
/// cannot tell it from a folder made later at its Ref: the contract says
/// why no list is given, and the user's yes is refused.
#[test]
fn a_folder_with_no_birth_time_is_given_no_list_and_says_why() {
    let s = Scratch::new();
    s.file("root/apps/room/app.html", "<p>");
    s.file(
        "root/apps/room/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let d = machine(&s);
    shell_call(
        &d,
        "consent.catalog",
        json!({"ref": "main:apps/room", "name": "waiting", "granted": true}),
    );
    crate::fsroot::without_birth_times(|| {
        let inspect = shell_call(&d, "artifact.inspect", json!({"ref": "main:apps/room"}));
        assert_eq!(
            inspect["result"]["contract"]["catalog"][0],
            json!({"name": "waiting", "consent": "required", "refused": "identity"})
        );
        let given = shell_call(
            &d,
            "consent.catalog",
            json!({"ref": "main:apps/room", "name": "waiting", "granted": true}),
        );
        assert_eq!(given["error"]["data"]["reason"], "unsupported", "{given}");
        let taken = shell_call(
            &d,
            "consent.catalog",
            json!({"ref": "main:apps/room", "name": "waiting", "granted": false}),
        );
        assert!(taken["result"]["contract"].is_object(), "{taken}");
    });
    assert!(!s.text("state/consents.json").unwrap().contains("waiting"));
}

/// An app whose folder lies in another app's `data/` has its page written
/// by that app's page, under its data grants: it is given no list, and
/// its contract says why.
#[test]
fn an_app_in_another_apps_data_is_given_no_list() {
    let s = Scratch::new();
    s.file("root/apps/outer/app.html", "<p>");
    for at in [
        "apps/outer/data/inner",
        "apps/outer/DATA/deep/inner",
        "apps/own",
    ] {
        s.file(&format!("root/{at}/app.html"), "<p>");
        s.file(
            &format!("root/{at}/arti.json"),
            r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
        );
    }
    let d = machine(&s);
    for inner in [
        "main:apps/outer/data/inner",
        "main:apps/outer/DATA/deep/inner",
    ] {
        let inspect = shell_call(&d, "artifact.inspect", json!({"ref": inner}));
        assert_eq!(
            inspect["result"]["contract"]["catalog"][0],
            json!({"name": "waiting", "consent": "required", "refused": "data"}),
            "{inner}"
        );
        let given = shell_call(
            &d,
            "consent.catalog",
            json!({"ref": inner, "name": "waiting", "granted": true}),
        );
        assert_eq!(given["error"]["data"]["reason"], "unsupported", "{given}");
    }
    assert!(
        shell_call(
            &d,
            "consent.catalog",
            json!({"ref": "main:apps/own", "name": "waiting", "granted": true}),
        )["result"]["contract"]
            .is_object(),
        "an app in a folder of its own is given one"
    );
}

/// No write reads the consent records: while `consents.json` is not
/// valid, or cannot be read, a page's save, an answer and its prune, and
/// `app.create` go on as with no record.
#[test]
fn writes_go_on_whatever_the_consent_records() {
    use std::os::unix::fs::PermissionsExt;
    for broken in ["not valid", "unreadable"] {
        let s = Scratch::new();
        s.file("root/apps/desk/app.html", "<p>desk</p>");
        s.file(
            "root/apps/desk/arti.json",
            r#"{"arti": 2, "outbox": {"folder": "outbox", "receipts": "receipts.json"}, "waiting": {"file": "waiting.json"}, "catalog": {"waiting": {}}}"#,
        );
        s.file(
            "root/apps/desk/data/waiting.json",
            r#"{"version": 1, "items": [{"id": "q", "digest": "d1", "since": "2026-09-27T10:00:00Z", "title": "An item", "kind": "allow"}]}"#,
        );
        let d = machine(&s);
        let opened = shell_call(&d, "guest.open", json!({"ref": "main:apps/desk"}));
        let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
        s.file("state/consents.json", "{ not json");
        let records = s.path.join("state/consents.json");
        if broken == "unreadable"
            && !crate::testing::permissions_refuse(&s, "writes with consents.json unreadable")
        {
            continue;
        }
        if broken == "unreadable" {
            std::fs::set_permissions(&records, std::fs::Permissions::from_mode(0o000)).unwrap();
        }
        let saved = guest_tool(
            &d,
            &guest,
            "arti_save",
            json!({"app": "main:apps/desk", "file": "data/a.json", "text": "{}", "baseRevision": null}),
        );
        assert_eq!(saved["result"]["file"], "data/a.json", "{broken}: {saved}");
        let answered = shell_call(
            &d,
            "waiting.answer",
            json!({"app": "main:apps/desk", "item": "q", "digest": "d1", "allow": true}),
        );
        let id = answered["result"]["ref"]
            .as_str()
            .unwrap_or_else(|| panic!("{broken}: {answered}"))
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".json")
            .to_owned();
        s.file(
            "root/apps/desk/data/receipts.json",
            &json!({"version": 1, "items": [{"id": id, "status": "done", "at": "2026-09-28T00:01:00Z"}]})
                .to_string(),
        );
        let pruned = shell_call(&d, "waiting.prune", json!({"app": "main:apps/desk"}));
        assert_eq!(pruned["result"]["removed"], 1, "{broken}: {pruned}");
        let made = shell_call(
            &d,
            "app.create",
            json!({"name": "Room", "template": "room"}),
        );
        assert_eq!(made["result"]["ref"], "main:apps/room", "{broken}: {made}");
        std::fs::set_permissions(&records, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(s.text("state/consents.json").unwrap(), "{ not json");
    }
}

/// The workspace renamed under a running core: the core goes on in the
/// folder it opened, and `main` is still spelled as `sources.json` writes
/// it. An app made where a removed app was given the list is another
/// folder, and gets nothing; the app given the list in that folder is the
/// same folder, under a `main` spelled as when it was given, and keeps it.
#[test]
fn a_workspace_renamed_under_a_running_core_gives_no_list_to_an_app_made_again() {
    let s = Scratch::new();
    for app in ["room", "gone"] {
        s.file(&format!("root/apps/{app}/app.html"), "<p>");
        s.file(
            &format!("root/apps/{app}/arti.json"),
            r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
        );
    }
    let d = machine(&s);
    let consent = |app: &str| {
        shell_call(&d, "artifact.inspect", json!({"ref": app}))["result"]["contract"]["catalog"][0]
            ["consent"]
            .clone()
    };
    for app in ["main:apps/room", "main:apps/gone"] {
        shell_call(
            &d,
            "consent.catalog",
            json!({"ref": app, "name": "waiting", "granted": true}),
        );
        assert_eq!(consent(app), "granted");
    }
    std::fs::remove_dir_all(s.path.join("root/apps/gone")).unwrap();
    std::fs::rename(s.path.join("root"), s.path.join("moved")).unwrap();
    let made = shell_call(
        &d,
        "app.create",
        json!({"name": "Gone", "template": "room"}),
    );
    assert_eq!(made["result"]["ref"], "main:apps/gone", "{made}");
    assert!(s.path.join("moved/apps/gone/app.html").exists());
    assert_eq!(consent("main:apps/gone"), "required");
    assert_eq!(consent("main:apps/room"), "granted");
}

/// An app whose folder is another app's `data/` has its page written by
/// that app's page: it is given no list.
#[test]
fn an_app_whose_folder_is_another_apps_data_is_given_no_list() {
    let s = Scratch::new();
    s.file("root/apps/outer/app.html", "<p>");
    s.file("root/apps/outer/data/app.html", "<p>");
    s.file(
        "root/apps/outer/data/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let d = machine(&s);
    let inspect = shell_call(
        &d,
        "artifact.inspect",
        json!({"ref": "main:apps/outer/data"}),
    );
    assert_eq!(
        inspect["result"]["contract"]["catalog"][0],
        json!({"name": "waiting", "consent": "required", "refused": "data"})
    );
}

/// An app in a mounted folder that lies inside another app's `data/` has
/// its page written by that app's page, whichever source reaches it: it
/// is given no list. No mount makes such a folder
/// (`spec/refs-and-storage.md` §1): one moved there on disk after it was
/// mounted does, until a table is built again.
#[test]
fn an_app_in_a_source_mounted_in_another_apps_data_is_given_no_list() {
    let s = Scratch::new();
    s.file("root/apps/outer/app.html", "<p>");
    s.dir("root/apps/outer/data");
    s.file("lab/site/app.html", "<p>");
    s.file(
        "lab/site/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let d = machine(&s);
    let mounted = shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("lab").to_str().unwrap()}),
    );
    let lab = mounted["result"]["source"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{mounted}"))
        .to_owned();
    std::fs::rename(s.path.join("lab"), s.path.join("root/apps/outer/data/lab")).unwrap();
    let site = format!("{lab}:site");
    let inspect = shell_call(&d, "artifact.inspect", json!({"ref": site}));
    assert_eq!(inspect["result"]["contract"]["kind"], "app", "{inspect}");
    assert_eq!(
        inspect["result"]["contract"]["catalog"][0],
        json!({"name": "waiting", "consent": "required", "refused": "data"})
    );
    let given = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": site, "name": "waiting", "granted": true}),
    );
    assert_eq!(given["error"]["data"]["reason"], "unsupported", "{given}");
}

/// An open page reads the list only while the folder at its Ref is the
/// one its page was opened from: a folder moved back while another's page
/// is open gives that page nothing.
#[test]
fn an_open_page_reads_no_list_given_to_a_folder_moved_in_after_it_opened() {
    let s = Scratch::new();
    let app = |at: &str| {
        s.file(&format!("root/{at}/app.html"), "<p>");
        s.file(
            &format!("root/{at}/arti.json"),
            r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
        );
    };
    app("apps/room");
    let d = machine(&s);
    let room = "main:apps/room";
    shell_call(
        &d,
        "consent.catalog",
        json!({"ref": room, "name": "waiting", "granted": true}),
    );
    let apps = s.path.join("root/apps");
    std::fs::rename(apps.join("room"), apps.join("away")).unwrap();
    app("apps/room");
    let opened = shell_call(&d, "guest.open", json!({"ref": room}));
    let other = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let read = || guest_tool(&d, &other, "arti_waiting", json!({"app": room}));
    assert_eq!(read()["error"]["data"]["reason"], "forbidden");
    std::fs::rename(apps.join("room"), apps.join("other")).unwrap();
    std::fs::rename(apps.join("away"), apps.join("room")).unwrap();
    let inspect = shell_call(&d, "artifact.inspect", json!({"ref": room}));
    assert_eq!(
        inspect["result"]["contract"]["catalog"],
        json!([{"name": "waiting", "consent": "granted"}]),
        "the folder given the list is back"
    );
    let moved = read();
    assert_eq!(moved["error"]["data"]["reason"], "forbidden", "{moved}");
}

/// Another folder read at the app's Ref ends no list given to the folder
/// that was there: back at its Ref, that folder gives it again.
#[test]
fn another_folder_read_at_the_ref_ends_no_list_given_to_the_folder_that_was_there() {
    let s = Scratch::new();
    s.file("root/apps/room/app.html", "<p>");
    s.file(
        "root/apps/room/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let d = machine(&s);
    let room = "main:apps/room";
    let consent = || {
        shell_call(&d, "artifact.inspect", json!({"ref": room}))["result"]["contract"]["catalog"]
            .clone()
    };
    shell_call(
        &d,
        "consent.catalog",
        json!({"ref": room, "name": "waiting", "granted": true}),
    );
    let apps = s.path.join("root/apps");
    std::fs::rename(apps.join("room"), apps.join("away")).unwrap();
    s.file("root/apps/room/app.html", "<p>");
    s.file("root/apps/room/arti.json", r#"{ "arti": 2 }"#);
    assert_eq!(consent(), Value::Null, "another folder that asks for none");
    std::fs::remove_dir_all(apps.join("room")).unwrap();
    std::fs::rename(apps.join("away"), apps.join("room")).unwrap();
    assert_eq!(
        consent(),
        json!([{"name": "waiting", "consent": "granted"}])
    );
}

/// A page is judged where its entry resolves: an entry a link inside the
/// app takes into the `data/` of an app within it, by a file link or a
/// folder link, is written by that app's page, so it is given no list.
#[test]
fn an_entry_a_link_takes_into_an_inner_apps_data_is_given_no_list() {
    let s = Scratch::new();
    let asks = r#"{ "arti": 2, "catalog": { "waiting": {} } }"#;
    s.file("root/apps/hub/arti.json", asks);
    s.file("root/apps/hub/inner/app.html", "<p>");
    s.file("root/apps/hub/inner/data/page.html", "<p>");
    std::os::unix::fs::symlink(
        "inner/data/page.html",
        s.path.join("root/apps/hub/app.html"),
    )
    .unwrap();
    s.file(
        "root/apps/web/arti.json",
        r#"{ "arti": 2, "entry": "web/page.html", "catalog": { "waiting": {} } }"#,
    );
    s.file("root/apps/web/inner/app.html", "<p>");
    s.file("root/apps/web/inner/data/page.html", "<p>");
    std::os::unix::fs::symlink("inner/data", s.path.join("root/apps/web/web")).unwrap();
    let d = machine(&s);
    for app in ["main:apps/hub", "main:apps/web"] {
        let inspect = shell_call(&d, "artifact.inspect", json!({"ref": app}));
        assert_eq!(
            inspect["result"]["contract"]["catalog"][0],
            json!({"name": "waiting", "consent": "required", "refused": "data"}),
            "{app}: {inspect}"
        );
        let given = shell_call(
            &d,
            "consent.catalog",
            json!({"ref": app, "name": "waiting", "granted": true}),
        );
        assert_eq!(given["error"]["data"]["reason"], "unsupported", "{given}");
    }
}

/// A refusal judged of where an app's page lies ends the list given to its
/// folder, at the contract's read, so the list never comes back to a page
/// someone else wrote meanwhile: once the cause goes, the user gives it
/// again. One counted for what could not be judged hides the list and
/// ends nothing: once the page can be judged again, the list is read
/// again.
#[test]
fn a_refusal_judged_ends_the_list_and_one_not_judged_hides_it() {
    let s = Scratch::new();
    s.file(
        "root/apps/hub/arti.json",
        r#"{ "arti": 2, "entry": "inner/data/page.html", "catalog": { "waiting": {} } }"#,
    );
    s.file("root/apps/hub/inner/data/page.html", "<p>");
    let d = machine(&s);
    let hub = "main:apps/hub";
    let list = || {
        shell_call(&d, "artifact.inspect", json!({"ref": hub}))["result"]["contract"]["catalog"][0]
            .clone()
    };
    let given = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": hub, "name": "waiting", "granted": true}),
    );
    assert_eq!(
        given["result"]["contract"]["catalog"][0]["consent"], "granted",
        "{given}"
    );
    // `inner` becomes an app whose entry cannot be read now: where the
    // page lies cannot be judged.
    s.file("root/apps/hub/inner/app.html", "<p>");
    crate::catalog::answer_forbidden(crate::testing::rel("apps/hub/inner/app.html"));
    assert_eq!(
        list(),
        json!({"name": "waiting", "consent": "required", "refused": "data"})
    );
    crate::catalog::answer_as_the_disk();
    std::fs::remove_file(s.path.join("root/apps/hub/inner/app.html")).unwrap();
    assert_eq!(
        list(),
        json!({"name": "waiting", "consent": "granted"}),
        "a refusal not judged ends nothing"
    );
    // Judged: the page lies in `inner`'s `data/`, which its page writes.
    s.file("root/apps/hub/inner/app.html", "<p>");
    assert_eq!(
        list(),
        json!({"name": "waiting", "consent": "required", "refused": "data"})
    );
    std::fs::remove_file(s.path.join("root/apps/hub/inner/app.html")).unwrap();
    assert_eq!(
        list(),
        json!({"name": "waiting", "consent": "required"}),
        "a refusal judged ended the list"
    );
}

/// What the core cannot judge of where an app's page lies counts as lying
/// there: a folder before a `data` segment that cannot be classified
/// refuses the list, the contract is still read, and the user takes the
/// list back. The folder's entry answers as a file the user may not read,
/// and its permissions are taken away where that refuses this process
/// (root passes them).
#[test]
fn a_page_that_cannot_be_judged_is_refused_its_list_and_the_list_is_taken_back() {
    for unread in ["answered", "permissions"] {
        page_that_cannot_be_judged(unread);
    }
}

fn page_that_cannot_be_judged(unread: &str) {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    if unread == "permissions"
        && !crate::testing::permissions_refuse(&s, "a page beside an entry that cannot be read")
    {
        return;
    }
    s.file(
        "root/apps/hub/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    s.file("root/apps/hub/app.html", "<p>");
    let d = machine(&s);
    let hub = "main:apps/hub";
    let given = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": hub, "name": "waiting", "granted": true}),
    );
    assert_eq!(
        given["result"]["contract"]["catalog"][0]["consent"], "granted",
        "{given}"
    );
    s.file(
        "root/apps/hub/arti.json",
        r#"{ "arti": 2, "entry": "inner/data/page.html", "catalog": { "waiting": {} } }"#,
    );
    s.file("root/apps/hub/inner/data/page.html", "<p>");
    // `inner`'s entry cannot be read, so `inner` cannot be classified, and
    // the page lies in another app's `data/`.
    s.file("root/apps/hub/inner/app.html", "<p>");
    let page = s.path.join("root/apps/hub/inner/app.html");
    if unread == "permissions" {
        std::fs::set_permissions(&page, std::fs::Permissions::from_mode(0o000)).unwrap();
    } else {
        crate::catalog::answer_forbidden(crate::testing::rel("apps/hub/inner/app.html"));
    }
    let inspect = shell_call(&d, "artifact.inspect", json!({"ref": hub}));
    let taken = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": hub, "name": "waiting", "granted": false}),
    );
    std::fs::set_permissions(&page, std::fs::Permissions::from_mode(0o644)).unwrap();
    crate::catalog::answer_as_the_disk();
    assert_eq!(
        inspect["result"]["contract"]["catalog"][0],
        json!({"name": "waiting", "consent": "required", "refused": "data"}),
        "{unread}: {inspect}"
    );
    assert_eq!(
        taken["result"]["contract"]["catalog"][0],
        json!({"name": "waiting", "consent": "required", "refused": "data"}),
        "{unread}: {taken}"
    );
    let records = std::fs::read_to_string(s.path.join("state/consents.json")).unwrap_or_default();
    assert!(!records.contains("waiting"), "{unread}: {records}");
}

/// An app whose page lies in a folder another source is, below the app's
/// folder, has its page written under that source's grants, which no
/// walk of that source knows is an entry: it is given no list. A source
/// at or above the app's folder reaches it as an app too, whose walk
/// reads its manifest: a create-only folder there takes no missing page.
/// No mount makes such folders (`spec/refs-and-storage.md` §1): folders
/// mounted apart and moved into one another on disk since do, until a
/// table is built again. The refusal is judged, and ends the list given
/// before.
#[test]
fn an_app_whose_page_lies_in_a_source_mounted_inside_it_is_given_no_list() {
    let s = Scratch::new();
    s.dir("one/apps");
    s.file(
        "two/site/arti.json",
        r#"{ "arti": 2, "entry": "pub/index.html", "catalog": { "waiting": {} } }"#,
    );
    s.file("two/site/pub/index.html", "<p>");
    s.file("three/pub/index.html", "<p>");
    let d = machine(&s);
    let site = "main:apps/site";
    let list = || {
        shell_call(&d, "artifact.inspect", json!({"ref": site}))["result"]["contract"]["catalog"][0]
            .clone()
    };
    let mount = |rel: &str| {
        let mounted = shell_call(
            &d,
            "source.mount",
            json!({"path": s.path.join(rel).to_str().unwrap()}),
        );
        mounted["result"]["source"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{mounted}"))
            .to_owned()
    };
    let _ = mount("one/apps");
    let site_source = mount("two/site");
    let _ = mount("three/pub");
    std::fs::rename(s.path.join("one/apps"), s.path.join("root/apps")).unwrap();
    std::fs::rename(s.path.join("two/site"), s.path.join("root/apps/site")).unwrap();
    assert_eq!(
        list(),
        json!({"name": "waiting", "consent": "required"}),
        "a source at or above the app's folder"
    );
    let given = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": site, "name": "waiting", "granted": true}),
    );
    assert_eq!(
        given["result"]["contract"]["catalog"][0]["consent"], "granted",
        "{given}"
    );
    std::fs::remove_file(s.path.join("root/apps/site/pub/index.html")).unwrap();
    let grants = crate::rpc::McpGrants {
        create: vec![format!("{site_source}:pub")],
        ..crate::rpc::McpGrants::default()
    };
    let agent = d.mint_mcp(&Ctx::background(), "c", &grants).unwrap();
    let made = rpc(
        &d,
        &agent,
        "file.create",
        json!({"ref": format!("{site_source}:pub/index.html"), "content": "<p>"}),
    );
    assert_eq!(made["error"]["data"]["reason"], "forbidden", "{made}");
    std::fs::remove_dir(s.path.join("root/apps/site/pub")).unwrap();
    std::fs::rename(s.path.join("three/pub"), s.path.join("root/apps/site/pub")).unwrap();
    assert_eq!(
        list(),
        json!({"name": "waiting", "consent": "required", "refused": "source"})
    );
    let given = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": site, "name": "waiting", "granted": true}),
    );
    assert_eq!(given["error"]["data"]["reason"], "unsupported", "{given}");
    // Judged, the refusal ended the list given before: once the source
    // is off the page's path, the user gives it again.
    std::fs::rename(s.path.join("root/apps/site/pub"), s.path.join("three/pub")).unwrap();
    s.file("root/apps/site/pub/index.html", "<p>");
    assert_eq!(list(), json!({"name": "waiting", "consent": "required"}));
}

/// The contract of an app judged across sources, stopped at any step,
/// answers that it stopped or answers whole: a stop never keeps a list
/// the sources refuse, nor refuses one for a folder it did not judge. The
/// sources are given, so that no request reads them again: given apart,
/// as no table holds overlapping folders, and moved into one another on
/// disk since.
#[test]
fn a_contract_judged_across_sources_stopped_at_any_step_answers_whole_or_stopped() {
    let s = Scratch::new();
    s.file(
        "root/apps/site/arti.json",
        r#"{ "arti": 2, "entry": "pub/index.html", "catalog": { "waiting": {} } }"#,
    );
    s.file("pub/index.html", "<p>");
    s.file("root/apps/outer/app.html", "<p>");
    s.dir("root/apps/outer/data");
    s.file("lab/feed/app.html", "<p>");
    s.file(
        "lab/feed/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    // Judged whole, these two refuse nothing, so a stop taken for what
    // cannot be judged would answer a refusal.
    s.file(
        "root/apps/plain/arti.json",
        r#"{ "arti": 2, "entry": "pages/day/index.html", "catalog": { "waiting": {} } }"#,
    );
    s.file("root/apps/plain/pages/day/index.html", "<p>");
    s.file("desk/feed/app.html", "<p>");
    s.file(
        "desk/feed/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let source = |id: &str, rel: &str| crate::rpc::SourceConfig {
        id: id.into(),
        root: s.path.join(rel),
    };
    let d = crate::testing::on_fake_clock(crate::rpc::Config {
        sources: vec![
            source("main", "root"),
            source("pub", "pub"),
            source("lab", "lab"),
            source("desk", "desk"),
        ],
        state: Some(s.path.join("state")),
        workspace: None,
    });
    for (from, to) in [
        ("pub", "root/apps/site/pub"),
        ("lab", "root/apps/outer/data/lab"),
        ("desk", "root/apps/outer/desk"),
    ] {
        std::fs::rename(s.path.join(from), s.path.join(to)).unwrap();
    }
    for (app, refused) in [
        ("main:apps/site", json!("source")),
        ("lab:feed", json!("data")),
        ("main:apps/plain", Value::Null),
        ("desk:feed", Value::Null),
    ] {
        let params = json!({"ref": app});
        let whole = stopped_at_each_step(app, |ctx| {
            let request =
                json!({"jsonrpc": "2.0", "id": 1, "method": "artifact.inspect", "params": params})
                    .to_string();
            let answer = d.call(ctx, &Principal::shell(), &request);
            serde_json::from_str(answer.text().unwrap()).unwrap()
        });
        assert_eq!(
            whole["result"]["contract"]["catalog"][0]["refused"], refused,
            "{app}: {whole}"
        );
    }
}

/// What cannot be judged of an app around a page refuses the page's list:
/// a folder named `data` along the page's path whose parent cannot be
/// opened now, or whose entry cannot be read now, is never taken for no
/// app. Other judgments of that folder do not change.
#[test]
fn an_app_around_a_page_that_cannot_be_judged_refuses_its_list() {
    for (forbidden, what) in [
        ("apps/hub", "the app's folder"),
        ("apps/hub/app.html", "the app's entry"),
    ] {
        let s = Scratch::new();
        s.file("root/apps/hub/app.html", "<p>");
        s.file("root/apps/hub/data/x/site/app.html", "<p>");
        s.file(
            "root/apps/hub/data/x/site/arti.json",
            r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
        );
        let d = machine(&s);
        crate::catalog::answer_forbidden(crate::testing::rel(forbidden));
        let inspect = shell_call(
            &d,
            "artifact.inspect",
            json!({"ref": "main:apps/hub/data/x/site"}),
        );
        assert_eq!(
            inspect["result"]["contract"]["catalog"][0]["refused"], "data",
            "{what}: {inspect}"
        );
        if forbidden.ends_with(".html") {
            let hub = shell_call(&d, "artifact.inspect", json!({"ref": "main:apps/hub"}));
            assert_eq!(
                hub["result"]["kind"], "folder",
                "an entry that cannot be read still makes no app elsewhere: {hub}"
            );
        }
    }
}

/// Taking a list back never needs the app's contract: the user's no ends
/// what the record holds for the Ref, whatever the state of the folder's
/// `data/`, and the reply carries the contract only where it can be read.
#[test]
fn a_list_is_taken_back_whatever_the_state_of_the_apps_data() {
    use std::os::unix::fs::PermissionsExt;
    for broken in ["a special file", "unreadable"] {
        let s = Scratch::new();
        if broken == "unreadable"
            && !crate::testing::permissions_refuse(&s, "a list taken back with data/ unreadable")
        {
            continue;
        }
        s.file("root/apps/room/app.html", "<p>");
        s.file(
            "root/apps/room/arti.json",
            r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
        );
        s.file("root/apps/room/data/notes.json", "{}");
        let d = machine(&s);
        let room = "main:apps/room";
        let given = shell_call(
            &d,
            "consent.catalog",
            json!({"ref": room, "name": "waiting", "granted": true}),
        );
        assert_eq!(
            given["result"]["contract"]["catalog"][0]["consent"], "granted",
            "{given}"
        );
        let data = s.path.join("root/apps/room/data");
        if broken == "unreadable" {
            std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o000)).unwrap();
        } else {
            std::fs::remove_dir_all(&data).unwrap();
            let made = std::process::Command::new("mkfifo")
                .arg(&data)
                .status()
                .unwrap();
            assert!(made.success());
        }
        let inspect = shell_call(&d, "artifact.inspect", json!({"ref": room}));
        let taken = shell_call(
            &d,
            "consent.catalog",
            json!({"ref": room, "name": "waiting", "granted": false}),
        );
        if broken == "unreadable" {
            std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(
            inspect.get("error").is_some(),
            "{broken}: the contract cannot be read: {inspect}"
        );
        assert_eq!(taken["result"], json!({}), "{broken}: {taken}");
        let records =
            std::fs::read_to_string(s.path.join("state/consents.json")).unwrap_or_default();
        assert!(!records.contains("waiting"), "{broken}: {records}");
    }
}

/// A source whose own folder cannot be read now is not judged by the data
/// rule across sources, and counts as lying there: while another source
/// is mounted, its app is refused the list it was given, as where a folder
/// on the way cannot be read. Not judged, the refusal ends nothing.
#[test]
fn an_app_in_a_source_whose_folder_cannot_be_read_now_is_refused_its_list() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    if !crate::testing::permissions_refuse(&s, "a source whose folder cannot be read now") {
        return;
    }
    s.file("root/apps/notes/app.html", "<p>");
    s.file(
        "root/apps/notes/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    s.file("lab/x.md", "lab");
    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [{"id": "lab", "root": s.path.join("lab")}]}).to_string(),
    );
    let d = machine(&s);
    let notes = "main:apps/notes";
    let given = shell_call(
        &d,
        "consent.catalog",
        json!({"ref": notes, "name": "waiting", "granted": true}),
    );
    assert_eq!(
        given["result"]["contract"]["catalog"][0]["consent"], "granted",
        "{given}"
    );
    let top = s.root_path();
    std::fs::set_permissions(&top, std::fs::Permissions::from_mode(0o311)).unwrap();
    let inspect = shell_call(&d, "artifact.inspect", json!({"ref": notes}));
    std::fs::set_permissions(&top, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        inspect["result"]["contract"]["catalog"][0]["refused"], "data",
        "{inspect}"
    );
    let inspect = shell_call(&d, "artifact.inspect", json!({"ref": notes}));
    assert_eq!(
        inspect["result"]["contract"]["catalog"][0],
        json!({"name": "waiting", "consent": "granted"}),
        "a refusal not judged ends nothing: {inspect}"
    );
}

/// The folder at `rel` in the scratch, as `source.mount` and
/// `source.setMain` take it.
fn picked_at(s: &Scratch, rel: &str) -> Value {
    json!({"path": s.path.join(rel).to_str().unwrap()})
}

/// The sources `source.list` gives the shell.
fn shell_sources(d: &Dispatcher) -> Value {
    shell_call(d, "source.list", json!({}))["result"]["sources"].clone()
}

/// The refusal of a folder that overlaps a source: its Ref there, where
/// it is reached at one, and the sources it overlaps.
fn assert_overlap(answer: &Value, at: Option<&str>, sources: &Value, why: &str) {
    let data = &answer["error"]["data"];
    assert_eq!(data["reason"], "forbidden", "{why}: {answer}");
    assert_eq!(data["detail"], "overlap", "{why}: {answer}");
    assert_eq!(data["op"], "mount", "{why}: {answer}");
    assert_eq!(&data["sources"], sources, "{why}: {answer}");
    assert_eq!(data["ref"].as_str(), at, "{why}: {answer}");
}

/// `sources.json` naming `main`, when given, and the mounted `sources`;
/// `pad` spaces after it, so that each version has a size of its own.
fn sources_file(s: &Scratch, main: Option<&str>, sources: &[(&str, &str)], pad: usize) {
    let mut file = json!({
        "version": 1,
        "sources": sources
            .iter()
            .map(|(id, rel)| json!({"id": id, "root": s.path.join(rel)}))
            .collect::<Vec<Value>>(),
    });
    if let Some(main) = main {
        file["main"] = json!(s.path.join(main));
    }
    s.file("state/sources.json", &format!("{file}{}", " ".repeat(pad)));
}

/// A folder inside a source's, or around sources', is refused before
/// anything is written (`spec/refs-and-storage.md` §1): one inside says
/// the Ref it is reached at already, one around names what it holds.
#[test]
fn a_folder_inside_or_around_a_source_is_not_mounted() {
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<p>");
    s.file("outer/disk/notes/a.md", "a");
    s.file("outer/lab/b.md", "b");
    let d = machine(&s);
    for folder in ["outer/disk", "outer/lab"] {
        let mounted = shell_call(&d, "source.mount", picked_at(&s, folder));
        assert_eq!(mounted["result"]["source"]["available"], true, "{mounted}");
    }
    let file = s.text("state/sources.json");
    let listed = shell_sources(&d);
    for (folder, at, sources) in [
        ("root/apps", Some("main:apps"), json!(["main"])),
        ("root/apps/w", Some("main:apps/w"), json!(["main"])),
        ("outer/disk/notes", Some("disk:notes"), json!(["disk"])),
        ("outer", None, json!(["disk", "lab"])),
    ] {
        let refused = shell_call(&d, "source.mount", picked_at(&s, folder));
        assert_overlap(&refused, at, &sources, folder);
    }
    // The scratch's top holds every source, and machine state, which is
    // said first.
    let refused = shell_call(&d, "source.mount", picked_at(&s, ""));
    assert_eq!(
        refused["error"]["data"]["detail"], "machine_state",
        "{refused}"
    );
    assert_eq!(s.text("state/sources.json"), file, "nothing is written");
    assert_eq!(shell_sources(&d), listed);
}

/// A source's own folder, by whatever path reaches it, answers that
/// source and adds none: twice, through a link, and by another spelling
/// where the volume does not tell spellings apart.
#[test]
fn a_sources_own_folder_by_any_path_answers_that_source() {
    let s = Scratch::new();
    s.file("Disk/a.md", "a");
    s.file("Caf\u{e9}/b.md", "b");
    s.symlink("link", s.path.join("Disk"));
    s.symlink("home", s.root_path());
    let d = machine(&s);
    for (folder, id) in [("Disk", "disk"), ("Caf\u{e9}", "caf")] {
        let mounted = shell_call(&d, "source.mount", picked_at(&s, folder));
        assert_eq!(mounted["result"]["source"]["id"], id, "{mounted}");
    }
    let file = s.text("state/sources.json");
    let mut paths = vec![
        ("Disk", "disk"),
        ("link", "disk"),
        ("home", "main"),
        ("link/", "disk"),
    ];
    // Another spelling reaches the folder only on a volume that does not
    // tell spellings apart; elsewhere it names nothing, and mounts nothing.
    for (spelling, id) in [("disk", "disk"), ("DISK", "disk"), ("Cafe\u{301}", "caf")] {
        if s.path.join(spelling).is_dir() {
            paths.push((spelling, id));
        } else {
            let missing = shell_call(&d, "source.mount", picked_at(&s, spelling));
            assert_eq!(
                missing["error"]["data"]["reason"], "unavailable",
                "{missing}"
            );
        }
    }
    for (path, id) in paths {
        let again = shell_call(&d, "source.mount", picked_at(&s, path));
        assert_eq!(again["result"]["source"]["id"], id, "{path}: {again}");
        assert_eq!(
            again["result"]["source"]["available"], true,
            "{path}: {again}"
        );
    }
    assert_eq!(s.text("state/sources.json"), file, "no second source");
    assert_eq!(shell_sources(&d).as_array().map(Vec::len), Some(3));
}

/// `source.setMain` onto a folder that is, is inside, or is around a
/// mounted source's is refused before anything changes: no record is
/// cleared, no device's writes are taken, and the default folder is not
/// made.
#[test]
fn set_main_onto_a_folder_that_overlaps_a_mounted_source_changes_nothing() {
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<p>");
    s.file("outer/disk/notes/a.md", "a");
    // The default folder lies in what will be `disk`; `root` is in use.
    sources_file(&s, Some("root"), &[], 0);
    let d = s.machine(s.path.join("outer/disk/ws"));
    let mounted = shell_call(&d, "source.mount", picked_at(&s, "outer/disk"));
    assert_eq!(mounted["result"]["source"]["id"], "disk", "{mounted}");
    shell_call(
        &d,
        "access.set",
        json!({"access": {"version": 1, "apps": [{"ref": "main:apps/w", "visible": true}]}}),
    );
    s.file(
        "state/devices.json",
        &json!({"version": 1, "on": true, "port": 7790, "devices": [
            {"id": "d-0123456789abcdef", "name": "Test phone",
                "secret": format!("sha256:{}", "0".repeat(64)),
                "apps": ["main:apps/w"], "documents": true}
        ]})
        .to_string(),
    );
    let files = || {
        ["sources.json", "agents.json", "devices.json"].map(|name| s.text(&format!("state/{name}")))
    };
    let before = files();
    for (params, at, sources) in [
        (picked_at(&s, "outer/disk"), Some("disk:."), json!(["disk"])),
        (
            picked_at(&s, "outer/disk/notes"),
            Some("disk:notes"),
            json!(["disk"]),
        ),
        (picked_at(&s, "outer"), None, json!(["disk"])),
        (json!({}), None, json!(["disk"])),
    ] {
        let refused = shell_call(&d, "source.setMain", params.clone());
        assert_overlap(&refused, at, &sources, &params.to_string());
    }
    assert_eq!(files(), before, "nothing is cleared or taken");
    assert!(
        !s.path.join("outer/disk/ws").exists(),
        "the default folder is not made"
    );
    let read = shell_call(&d, "file.read", json!({"ref": "main:apps/w/app.html"}));
    assert_eq!(read["result"]["content"], "<p>", "{read}");
}

/// A table read from a `sources.json` that names folders that overlap
/// keeps the earlier source, `main` first: the later is listed, not
/// available, naming the source it overlaps to a caller shown that
/// source, and its Refs reach nothing.
#[test]
fn a_table_read_from_sources_json_keeps_the_earlier_of_two_overlapping_folders() {
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<p>");
    s.file("outer/inner/a.md", "a");
    let d = machine(&s);
    let state = |listed: &Value, id: &str| {
        let source = listed
            .as_array()
            .and_then(|all| all.iter().find(|source| source["id"] == id))
            .unwrap_or_else(|| panic!("{id} is listed: {listed}"));
        (source["available"].clone(), source["overlaps"].clone())
    };
    // The sources the file names, and each one's id, whether it is
    // available, and the source it overlaps.
    type Listed<'a> = &'a [(&'a str, bool, Option<&'a str>)];
    let cases: [(&[(&str, &str)], Listed<'_>); 4] = [
        (
            &[("apps", "root/apps")],
            &[("main", true, None), ("apps", false, Some("main"))],
        ),
        (
            &[("again", "root")],
            &[("main", true, None), ("again", false, Some("main"))],
        ),
        (
            &[("outer", "outer"), ("inner", "outer/inner")],
            &[("outer", true, None), ("inner", false, Some("outer"))],
        ),
        (
            &[("inner", "outer/inner"), ("outer", "outer")],
            &[("inner", true, None), ("outer", false, Some("inner"))],
        ),
    ];
    for (pad, (sources, expected)) in cases.into_iter().enumerate() {
        sources_file(&s, None, sources, pad);
        let listed = shell_sources(&d);
        for (id, available, overlaps) in expected {
            assert_eq!(
                state(&listed, id),
                (json!(available), overlaps.map_or(Value::Null, |o| json!(o))),
                "{id}: {listed}"
            );
        }
    }
    let read = shell_call(&d, "file.read", json!({"ref": "outer:inner/a.md"}));
    assert_eq!(read["error"]["data"]["reason"], "unavailable", "{read}");
    let read = shell_call(&d, "file.read", json!({"ref": "inner:a.md"}));
    assert_eq!(read["result"]["content"], "a", "{read}");
    // An agent shown `outer` and not `inner` learns it is not available,
    // never which source it overlaps.
    let grants = crate::rpc::McpGrants {
        read: vec!["outer:.".into()],
        ..crate::rpc::McpGrants::default()
    };
    let agent = d.mint_mcp(&Ctx::background(), "c", &grants).unwrap();
    let listed = rpc(&d, &agent, "source.list", json!({}));
    assert_eq!(
        listed["result"]["sources"],
        json!([{"id": "outer", "name": "outer", "kind": "mounted", "available": false}]),
        "{listed}"
    );
}

/// A source whose folder did not open when the table was built is
/// judged by the table that opens it: the earlier source in the file
/// keeps its place, `main` always, and the later is listed overlapping
/// it. Until then the one that opened is available and the other is not.
#[test]
fn a_source_that_opens_late_into_an_overlap_is_judged_by_the_table_that_opens_it() {
    let s = Scratch::new();
    s.file("outer/a.md", "a");
    let d = machine(&s);
    let summary = |d: &Dispatcher| {
        shell_sources(d)
            .as_array()
            .unwrap()
            .iter()
            .map(|source| {
                (
                    source["id"].as_str().unwrap().to_owned(),
                    source["available"] == true,
                    source["overlaps"].as_str().map(str::to_owned),
                )
            })
            .collect::<Vec<_>>()
    };
    let row = |id: &str, available: bool, overlaps: Option<&str>| {
        (id.to_owned(), available, overlaps.map(str::to_owned))
    };
    let mounted = [("late", "outer/late"), ("outer", "outer")];
    sources_file(&s, None, &mounted, 0);
    assert_eq!(
        summary(&d),
        [
            row("main", true, None),
            row("late", false, None),
            row("outer", true, None)
        ]
    );
    s.dir("outer/late");
    sources_file(&s, None, &mounted, 1);
    assert_eq!(
        summary(&d),
        [
            row("main", true, None),
            row("late", true, None),
            row("outer", false, Some("late"))
        ]
    );
    sources_file(&s, Some("box/ws"), &[("box", "box")], 2);
    s.dir("box");
    sources_file(&s, Some("box/ws"), &[("box", "box")], 3);
    assert_eq!(
        summary(&d),
        [row("main", false, None), row("box", true, None)]
    );
    s.dir("box/ws");
    sources_file(&s, Some("box/ws"), &[("box", "box")], 4);
    assert_eq!(
        summary(&d),
        [row("main", true, None), row("box", false, Some("main"))]
    );
}

/// A source whose folder did not open when the table was built, and
/// opens now, is judged by `source.mount` and `source.setMain`: the table
/// is read again first, so a folder inside or around it is refused, its
/// own folder by a link answers it, and it is available after, with
/// nothing written.
#[test]
fn a_source_that_did_not_open_is_judged_once_its_folder_opens() {
    type Asked<'a> = (&'a str, &'a str, Option<&'a str>, Value);
    let cases: [Asked<'_>; 4] = [
        ("source.mount", "box/x/notes", Some("x:notes"), json!(["x"])),
        ("source.mount", "box", None, json!(["x"])),
        ("source.setMain", "box/x/ws", Some("x:ws"), json!(["x"])),
        ("source.mount", "link", Some("x:."), Value::Null),
    ];
    for (method, folder, at, sources) in cases {
        let s = Scratch::new();
        let d = machine(&s);
        sources_file(&s, None, &[("x", "box/x")], 0);
        let available = |d: &Dispatcher| shell_sources(d)[1]["available"] == true;
        assert!(!available(&d), "{method} {folder}: x did not open");
        s.file("box/x/notes/a.md", "a");
        s.dir("box/x/ws");
        s.symlink("link", s.path.join("box/x"));
        assert!(!available(&d), "{method} {folder}: no table opened x yet");
        let file = s.text("state/sources.json");
        let answer = shell_call(&d, method, picked_at(&s, folder));
        if sources.is_null() {
            assert_eq!(answer["result"]["source"]["id"], "x", "{answer}");
        } else {
            assert_overlap(&answer, at, &sources, &format!("{method} {folder}"));
        }
        assert_eq!(s.text("state/sources.json"), file, "{method} {folder}");
        assert!(available(&d), "{method} {folder}: the table opened x");
    }
}

/// A mount is judged against every source whose folder opens, one listed
/// overlapping another included: a folder inside it is refused, naming
/// it, with no Ref, since none reaches it now.
#[test]
fn a_mount_is_judged_against_a_source_listed_overlapping() {
    let s = Scratch::new();
    s.dir("box/ws");
    s.file("box/other/a.md", "a");
    let d = machine(&s);
    sources_file(&s, Some("box/ws"), &[("box", "box")], 0);
    let listed = shell_sources(&d);
    assert_eq!(listed[1]["overlaps"], "main", "{listed}");
    let file = s.text("state/sources.json");
    let refused = shell_call(&d, "source.mount", picked_at(&s, "box/other"));
    assert_overlap(&refused, None, &json!(["box"]), "box/other");
    assert_eq!(s.text("state/sources.json"), file, "nothing is written");
}

/// Two mounts at once, each judged before the other is written: the
/// table keeps the first, and the second, found overlapping it once
/// written, is taken back out of `sources.json` and refused.
#[test]
fn of_two_overlapping_mounts_at_once_the_second_is_taken_back_and_refused() {
    let s = Scratch::new();
    s.file("x/y/a.md", "a");
    let d = machine(&s);
    shell_sources(&d);
    let mounted = |s: &Scratch| {
        let file = s.text("state/sources.json").unwrap_or_default();
        let file: Value = serde_json::from_str(&file).unwrap_or_default();
        file["sources"].as_array().map_or(0, Vec::len)
    };
    let hold = crate::rpc::dispatch::held::hold(&s.path.join("x/y"));
    std::thread::scope(|scope| {
        let first = scope.spawn(|| shell_call(&d, "source.mount", picked_at(&s, "x/y")));
        assert!(hold.reached(), "the first mount's table opens its folder");
        let second = scope.spawn(|| shell_call(&d, "source.mount", picked_at(&s, "x")));
        let begun = std::time::Instant::now();
        while mounted(&s) < 2 {
            assert!(begun.elapsed().as_secs() < 10, "the second is written");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(hold);
        let first = first.join().unwrap();
        let second = second.join().unwrap();
        assert_eq!(first["result"]["source"]["id"], "y", "{first}");
        assert_eq!(first["result"]["source"]["available"], true, "{first}");
        assert_overlap(&second, None, &json!(["y"]), "x");
    });
    assert_eq!(mounted(&s), 1, "the second is taken back");
    let listed = shell_sources(&d);
    assert_eq!(listed.as_array().map(Vec::len), Some(2), "{listed}");
    assert_eq!(listed[1]["id"], "y", "{listed}");
}

/// Of two mounts at once whose folders cannot be told apart, the later is
/// taken back out of `sources.json` and refused, as a mount whose place
/// cannot be told is: `y` holds a folder named as `other`'s folder above
/// it, shut, so whether `y` holds `other` cannot be told. Root passes every
/// permission, so it is looked for only where the folder refuses this
/// process.
#[test]
fn of_two_mounts_at_once_that_cannot_be_told_apart_the_second_is_taken_back() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.file("zz/other/a.md", "a");
    s.dir("y/zz");
    let shut = s.path.join("y/zz");
    let d = machine(&s);
    shell_sources(&d);
    let mode = |bits| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(bits));
    mode(0o000).unwrap();
    if std::fs::read_dir(&shut).is_ok() {
        mode(0o755).unwrap();
        return;
    }
    let mounted = |s: &Scratch| {
        let file = s.text("state/sources.json").unwrap_or_default();
        let file: Value = serde_json::from_str(&file).unwrap_or_default();
        file["sources"].as_array().map_or(0, Vec::len)
    };
    let hold = crate::rpc::dispatch::held::hold(&s.path.join("y"));
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(|| shell_call(&d, "source.mount", picked_at(&s, "y")));
        assert!(hold.reached(), "the first mount's table opens its folder");
        let second = scope.spawn(|| shell_call(&d, "source.mount", picked_at(&s, "zz/other")));
        let begun = std::time::Instant::now();
        while mounted(&s) < 2 {
            assert!(begun.elapsed().as_secs() < 10, "the second is written");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(hold);
        (first.join().unwrap(), second.join().unwrap())
    });
    let left = mounted(&s);
    mode(0o755).unwrap();
    assert_eq!(first["result"]["source"]["id"], "y", "{first}");
    let data = &second["error"]["data"];
    assert_eq!(data["detail"], "overlap_unknown", "{second}");
    assert_eq!(data["sources"], json!(["y"]), "{second}");
    assert_eq!(left, 1, "the second is taken back");
}

/// The ids `sources.json` names, in its order.
fn named(s: &Scratch) -> Vec<String> {
    let file = s.text("state/sources.json").unwrap_or_default();
    let file: Value = serde_json::from_str(&file).unwrap_or_default();
    file["sources"]
        .as_array()
        .map(|sources| {
            sources
                .iter()
                .filter_map(|s| s["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// A mount that the table built after it wrote lists not available is
/// taken back, though by where each folder lies now it overlaps nothing:
/// the table keeps `disk`'s folder by where it lay when it opened, at the
/// path of the folder that now holds the one mounted.
#[test]
fn a_mount_the_table_lists_overlapping_is_taken_back() {
    let s = Scratch::new();
    s.file("disk/a.md", "a");
    let d = machine(&s);
    shell_call(&d, "source.mount", picked_at(&s, "disk"));
    std::fs::rename(s.path.join("disk"), s.root_path().join("moved")).unwrap();
    s.dir("disk/sub");
    let refused = shell_call(&d, "source.mount", picked_at(&s, "disk/sub"));
    assert_overlap(&refused, None, &json!(["disk"]), "disk/sub");
    assert_eq!(named(&s), ["disk"]);
}

/// A mount is judged again by the folder its table opened at the path,
/// which its Refs reach, not the one the mount opened first: here the
/// path, a link, names another folder by the time the table opens it, one
/// whose place against `y` cannot be told, and the mount is taken back.
/// Root passes every permission, so it is looked for only where the
/// folder refuses this process.
#[test]
fn a_mount_is_judged_again_by_the_folder_its_table_opened() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.dir("a");
    s.dir("zz/other");
    s.dir("y/zz");
    let d = machine(&s);
    sources_file(&s, None, &[("y", "y")], 0);
    assert_eq!(shell_sources(&d)[1]["available"], true);
    let shut = s.path.join("y/zz");
    let mode = |bits| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(bits));
    mode(0o000).unwrap();
    if std::fs::read_dir(&shut).is_ok() {
        mode(0o755).unwrap();
        return;
    }
    let link = s.path.join("link");
    std::os::unix::fs::symlink(s.path.join("a"), &link).unwrap();
    let hold = crate::rpc::dispatch::held::hold(&link);
    let answer = std::thread::scope(|scope| {
        let mounting = scope.spawn(|| shell_call(&d, "source.mount", picked_at(&s, "link")));
        assert!(hold.reached(), "the table opens the path");
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(s.path.join("zz/other"), &link).unwrap();
        drop(hold);
        mounting.join().unwrap()
    });
    let left = named(&s);
    mode(0o755).unwrap();
    let data = &answer["error"]["data"];
    assert_eq!(data["detail"], "overlap_unknown", "{answer}");
    assert_eq!(data["sources"], json!(["y"]), "{answer}");
    assert_eq!(left, ["y"], "taken back");
}

/// A mount whose folder its table cannot open is taken back and refused
/// as unavailable: it was never judged by the folder its Refs would
/// reach. Here the path, a link, is gone by the time the table opens it.
#[test]
fn a_mount_its_table_cannot_open_is_taken_back() {
    let s = Scratch::new();
    s.dir("a");
    let d = machine(&s);
    let link = s.path.join("link");
    std::os::unix::fs::symlink(s.path.join("a"), &link).unwrap();
    let hold = crate::rpc::dispatch::held::hold(&link);
    let answer = std::thread::scope(|scope| {
        let mounting = scope.spawn(|| shell_call(&d, "source.mount", picked_at(&s, "link")));
        assert!(hold.reached(), "the table opens the path");
        std::fs::remove_file(&link).unwrap();
        drop(hold);
        mounting.join().unwrap()
    });
    assert_eq!(answer["error"]["data"]["reason"], "unavailable", "{answer}");
    assert!(named(&s).is_empty(), "taken back");
    assert_eq!(shell_sources(&d).as_array().map(Vec::len), Some(1));
}

/// Once a mount writes `sources.json` it is not stopped before it
/// answers (`spec/refs-and-storage.md` §5): stopped at each step, a mount
/// the table then takes back, and one it keeps, answer whole or that the
/// folder is unavailable, and leave the file naming the folder exactly
/// when they answer with it.
#[test]
fn a_mount_stopped_at_each_step_names_the_folder_only_when_it_is_mounted() {
    let s = Scratch::new();
    s.file("disk/a.md", "a");
    let d = machine(&s);
    shell_call(&d, "source.mount", picked_at(&s, "disk"));
    std::fs::rename(s.path.join("disk"), s.root_path().join("moved")).unwrap();
    s.dir("disk/sub");
    s.dir("apart");
    let mut pad = 0;
    for (rel, kept) in [("disk/sub", false), ("apart", true)] {
        let request = json!({
            "jsonrpc": "2.0", "id": 1, "method": "source.mount", "params": picked_at(&s, rel),
        })
        .to_string();
        let mut passed = 0;
        loop {
            let ctx = Ctx::stopping_after(passed);
            let answer = d.call(&ctx, &Principal::shell(), &request);
            let answer: Value = serde_json::from_str(answer.text().unwrap()).unwrap();
            let mounted = answer.get("result").is_some();
            let at = format!("{rel}, stopped after {passed} checks: {answer}");
            let added = named(&s).len() > 1;
            assert_eq!(added, mounted, "{at}");
            let data = &answer["error"]["data"];
            let why = (data["reason"].as_str(), data["detail"].as_str());
            assert!(
                mounted
                    || matches!(
                        why,
                        (Some("unavailable"), _) | (Some("forbidden"), Some("overlap"))
                    ),
                "{at}"
            );
            if added {
                pad += 1;
                sources_file(&s, None, &[("disk", "disk")], pad);
                shell_sources(&d);
            }
            if ctx.check().is_ok() {
                assert_eq!(mounted, kept, "{at}");
                break;
            }
            passed += 1;
            assert!(passed < 1_000, "never finished");
        }
    }
}

/// No source is, lies inside, or holds machine state: such a folder is
/// not mounted or made the workspace, refused with a detail that names no
/// path, and a table that names one lists it not available, saying why,
/// and keeps what was recorded for it until it is apart again.
#[test]
fn a_folder_around_or_inside_machine_state_is_never_a_source() {
    let s = Scratch::new();
    s.file("box/disk/apps/w/app.html", "<p>");
    s.file(
        "box/disk/apps/w/arti.json",
        r#"{ "arti": 2, "network": ["api.example.com"] }"#,
    );
    let d = machine(&s);
    s.dir("state/inner");
    let mounted = shell_call(&d, "source.mount", picked_at(&s, "box/disk"));
    assert_eq!(mounted["result"]["source"]["id"], "disk", "{mounted}");
    shell_call(&d, "consent.grant", json!({"ref": "disk:apps/w"}));
    let network = |d: &Dispatcher| {
        shell_call(d, "artifact.inspect", json!({"ref": "disk:apps/w"}))["result"]["contract"]
            ["network"]["consent"]
            .clone()
    };
    assert_eq!(network(&d), "granted");
    let file = s.text("state/sources.json");
    for (method, folder) in [
        ("source.mount", ""),
        ("source.mount", "state"),
        ("source.mount", "state/inner"),
        ("source.setMain", ""),
        ("source.setMain", "state/inner"),
    ] {
        let refused = shell_call(&d, method, picked_at(&s, folder));
        let data = &refused["error"]["data"];
        assert_eq!(
            data["detail"], "machine_state",
            "{method} {folder}: {refused}"
        );
        assert!(data.get("ref").is_none(), "{refused}");
        assert!(data.get("sources").is_none(), "{refused}");
        assert_eq!(s.text("state/sources.json"), file, "{method} {folder}");
    }
    let given = s.text("state/consents.json");
    // Another program writes a table that names folders around and inside
    // machine state.
    sources_file(&s, None, &[("disk", ""), ("own", "state/inner")], 0);
    let listed = shell_sources(&d);
    assert_eq!(listed[0]["available"], true, "{listed}");
    for index in [1, 2] {
        assert_eq!(listed[index]["available"], false, "{listed}");
        assert_eq!(listed[index]["machineState"], true, "{listed}");
        assert!(listed[index].get("overlaps").is_none(), "{listed}");
    }
    let read = shell_call(&d, "file.read", json!({"ref": "disk:state/sources.json"}));
    assert_eq!(read["error"]["data"]["reason"], "unavailable", "{read}");
    assert_eq!(s.text("state/consents.json"), given, "nothing is cleared");
    sources_file(&s, None, &[("disk", "box/disk")], 1);
    let listed = shell_sources(&d);
    assert_eq!(
        listed[1],
        json!({"id": "disk", "name": "disk", "kind": "mounted", "available": true}),
        "{listed}"
    );
    assert_eq!(network(&d), "granted", "what the user gave is there");
}

/// Where a folder lies against a source cannot be told — a folder that
/// may hold it under its own names cannot be searched — it is not
/// mounted; a table counts it apart. Root passes every permission, so the
/// refusal is looked for only where the folder refuses this process.
#[test]
fn a_folder_whose_place_cannot_be_told_is_not_mounted() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.file("other/a.md", "a");
    let d = machine(&s);
    let real = std::fs::canonicalize(&s.path).unwrap();
    let first = real
        .components()
        .nth(1)
        .unwrap()
        .as_os_str()
        .to_str()
        .unwrap()
        .to_owned();
    let shut = s.root_path().join(&first);
    s.dir(&format!("root/{first}/inner"));
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let refuses = std::fs::read_dir(&shut).is_err();
    let answer = shell_call(&d, "source.mount", picked_at(&s, "other"));
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !refuses {
        return;
    }
    let data = &answer["error"]["data"];
    assert_eq!(data["detail"], "overlap_unknown", "{answer}");
    assert_eq!(data["sources"], json!(["main"]), "{answer}");
    assert!(data.get("machineState").is_none(), "{answer}");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    sources_file(&s, None, &[("other", "other")], 0);
    let listed = shell_sources(&d);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        listed[1]["available"], true,
        "a table counts it apart: {listed}"
    );
}

/// On macOS the data volume's folder holds the folders the system names
/// by their firmlinks (`/Users`, `/private/var`), whose `..` and paths
/// never lead through it: it, and each folder above it, is found holding
/// them by the path through it. The scratch lies there, with machine
/// state, so each is refused for that.
#[cfg(target_os = "macos")]
#[test]
fn the_data_volume_is_found_around_the_folders_its_firmlinks_name() {
    let data = std::path::Path::new("/System/Volumes/Data");
    let s = Scratch::new();
    let d = machine(&s);
    let real = std::fs::canonicalize(&s.path).unwrap();
    if !data.is_dir()
        || real.starts_with(data)
        || !data.join(real.strip_prefix("/").unwrap()).is_dir()
    {
        return;
    }
    let folders = [
        ("data", "/System/Volumes/Data"),
        ("volumes", "/System/Volumes"),
        ("system", "/System"),
    ];
    for (_, folder) in folders {
        let refused = shell_call(&d, "source.mount", json!({ "path": folder }));
        assert_eq!(
            refused["error"]["data"]["detail"], "machine_state",
            "{folder}: {refused}"
        );
    }
    let named: Vec<Value> = folders
        .iter()
        .map(|(id, root)| json!({"id": id, "root": root}))
        .collect();
    let file = json!({ "version": 1, "sources": named });
    s.file("state/sources.json", &file.to_string());
    let listed = shell_sources(&d);
    for index in 1..=3 {
        assert_eq!(listed[index]["machineState"], true, "{listed}");
    }
}

/// Nothing recorded for a source is cleared while it overlaps another:
/// its guest ends, its Refs reach nothing, and once the other is
/// unmounted it is available again with what the user gave it.
#[test]
fn a_source_that_overlaps_another_keeps_its_records_until_the_other_goes() {
    let s = Scratch::new();
    s.file("box/disk/apps/w/app.html", "<p>");
    s.file(
        "box/disk/apps/w/arti.json",
        r#"{ "arti": 2, "network": ["api.example.com"] }"#,
    );
    let d = machine(&s);
    let mounted = shell_call(&d, "source.mount", picked_at(&s, "box/disk"));
    assert_eq!(mounted["result"]["source"]["id"], "disk", "{mounted}");
    shell_call(&d, "consent.grant", json!({"ref": "disk:apps/w"}));
    shell_call(
        &d,
        "access.set",
        json!({"access": {"version": 1, "apps": [{"ref": "disk:apps/w", "visible": true}]}}),
    );
    let network = |d: &Dispatcher| {
        shell_call(d, "artifact.inspect", json!({"ref": "disk:apps/w"}))["result"]["contract"]
            ["network"]["consent"]
            .clone()
    };
    assert_eq!(network(&d), "granted");
    let opened = shell_call(&d, "guest.open", json!({"ref": "disk:apps/w"}));
    let guest = Principal::guest(opened["result"]["instance"].as_str().unwrap());
    let records = || [s.text("state/consents.json"), s.text("state/agents.json")];
    let given = records();
    // Another program writes a table whose earlier source holds `disk`.
    sources_file(&s, None, &[("box", "box"), ("disk", "box/disk")], 0);
    let listed = shell_sources(&d);
    assert_eq!(listed[2]["id"], "disk", "{listed}");
    assert_eq!(listed[2]["available"], false, "{listed}");
    assert_eq!(listed[2]["overlaps"], "box", "{listed}");
    let read = shell_call(&d, "file.read", json!({"ref": "disk:apps/w/app.html"}));
    assert_eq!(read["error"]["data"]["reason"], "unavailable", "{read}");
    let after = rpc(
        &d,
        &guest,
        "file.read",
        json!({"ref": "disk:apps/w/app.html"}),
    );
    assert_eq!(
        after["error"]["data"]["reason"], "forbidden",
        "its guest ended: {after}"
    );
    assert_eq!(records(), given, "nothing is cleared");
    let gone = shell_call(&d, "source.unmount", json!({"id": "box"}));
    assert_eq!(gone["result"], json!({}), "{gone}");
    let listed = shell_sources(&d);
    assert_eq!(
        listed[1],
        json!({"id": "disk", "name": "disk", "kind": "mounted", "available": true}),
        "{listed}"
    );
    assert_eq!(records(), given, "what the user gave is there");
    assert_eq!(network(&d), "granted");
}

/// A mounted folder moved on disk into another source's stays reached
/// under both in a process whose tables keep it, since a table reads
/// nothing of a folder it keeps, while a mount judges where it is now; a
/// process that starts opens the source at the folder it was mounted at,
/// where nothing is.
#[test]
fn a_folder_moved_into_another_source_is_kept_until_a_process_opens_it_again() {
    let s = Scratch::new();
    s.file("disk/a.md", "a");
    s.file("other/b.md", "b");
    let d = machine(&s);
    shell_call(&d, "source.mount", picked_at(&s, "disk"));
    std::fs::rename(s.path.join("disk"), s.root_path().join("disk")).unwrap();
    shell_call(&d, "source.mount", picked_at(&s, "other"));
    let listed = shell_sources(&d);
    assert_eq!(listed[1]["id"], "disk", "{listed}");
    assert_eq!(listed[1]["available"], true, "{listed}");
    let read = shell_call(&d, "file.read", json!({"ref": "disk:a.md"}));
    assert_eq!(read["result"]["content"], "a", "{read}");
    let read = shell_call(&d, "file.read", json!({"ref": "main:disk/a.md"}));
    assert_eq!(read["result"]["content"], "a", "{read}");
    // A mount reads where each folder lies now: a folder around the one
    // moved, under another name, is refused, naming it.
    s.dir("outer");
    std::fs::rename(s.root_path().join("disk"), s.path.join("outer/moved")).unwrap();
    let refused = shell_call(&d, "source.mount", picked_at(&s, "outer"));
    assert_overlap(&refused, None, &json!(["disk"]), "outer");
    let started = machine(&s);
    let listed = shell_sources(&started);
    assert_eq!(listed[1]["available"], false, "{listed}");
    assert!(listed[1].get("overlaps").is_none(), "{listed}");
}

/// A source listed overlapping keeps no folder: each table opens it by its
/// path again. So once the source it overlapped leaves, it reaches what
/// lies at its path now, never the folder it named before, which may have
/// moved into another source's under another name.
#[test]
fn a_source_listed_overlapping_is_opened_by_its_path_again() {
    let s = Scratch::new();
    s.file("x/inner/a.md", "a");
    s.dir("c");
    let d = machine(&s);
    sources_file(&s, None, &[("x", "x"), ("inner", "x/inner"), ("c", "c")], 0);
    let listed = shell_sources(&d);
    assert_eq!(listed[2]["overlaps"], "x", "{listed}");
    std::fs::rename(s.path.join("x/inner"), s.path.join("c/moved")).unwrap();
    sources_file(&s, None, &[("inner", "x/inner"), ("c", "c")], 1);
    let listed = shell_sources(&d);
    assert_eq!(listed[1]["id"], "inner", "{listed}");
    assert_eq!(
        listed[1]["available"], false,
        "nothing lies at its path: {listed}"
    );
    s.file("x/inner/b.md", "b");
    sources_file(&s, None, &[("inner", "x/inner"), ("c", "c")], 2);
    let listed = shell_sources(&d);
    assert_eq!(listed[1]["available"], true, "{listed}");
    let read = shell_call(&d, "file.read", json!({"ref": "inner:b.md"}));
    assert_eq!(read["result"]["content"], "b", "{read}");
}
