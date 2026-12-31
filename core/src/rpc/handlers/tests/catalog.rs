//! `catalog.list`, `catalog.apps`, `catalog.search`, and `artifact.inspect`
//! of what a listing shows.

use super::*;

#[test]
fn catalog_list_pages_through_a_folder_in_name_order() {
    let h = Harness::with(|s| {
        s.file("root/notes/b.md", "bb");
        s.file("root/notes/a.md", "a");
        s.file("root/notes/.hidden", "h");
        s.dir("root/notes/folder");
        s.file("root/outside.md", "o");
        s.symlink("root/notes/escape.md", "../../outside.md");
        s.file("root/notes/c.md", "c");
    });
    let all = h.ok("catalog.list", json!({"ref": "main:notes"}));
    let names: Vec<&str> = all["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["a.md", "b.md", "c.md", "folder"]);
    let first = &all["entries"][0];
    assert_eq!(
        (
            first["ref"].as_str(),
            first["kind"].as_str(),
            first["size"].as_u64()
        ),
        (Some("main:notes/a.md"), Some("file"), Some(1))
    );
    assert!(first["modified"].as_str().unwrap().ends_with('Z'));
    assert_eq!(all["entries"][3]["kind"], "folder");
    assert_eq!(all["entries"][3].get("size"), None);
    assert_eq!(all["truncated"], false);
    assert_eq!(all.get("cursor"), None);
    let page = h.ok("catalog.list", json!({"ref": "main:notes", "limit": 2}));
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);
    assert_eq!(page["cursor"], "b.md");
    let next = h.ok(
        "catalog.list",
        json!({"ref": "main:notes", "limit": 2, "cursor": "b.md"}),
    );
    let names: Vec<&str> = next["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["c.md", "folder"]);
    assert_eq!(next.get("cursor"), None);
    let (why, _) = h.fails("catalog.list", json!({"ref": "main:notes/a.md"}));
    assert_eq!(why, "unsupported");
}

#[test]
fn catalog_list_tells_apps_from_folders_and_files_by_their_kind() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/journal/app.html", "<p>");
        s.file("root/apps/notes.md", "x");
        s.file("root/apps/logo.PNG", "x");
        s.file(
            "root/apps/folder/arti.json",
            r#"{ "arti": 2, "name": "Reports", "icon": "folder", "sort": "name" }"#,
        );
    });
    let listed = h.ok("catalog.list", json!({"ref": "main:apps"}));
    let entries = listed["entries"].as_array().unwrap();
    let find = |r: &str| entries.iter().find(|e| e["ref"] == r).unwrap().clone();
    assert_eq!(find("main:apps/tasks")["kind"], "app");
    assert_eq!(find("main:apps/tasks")["manifest"]["state"], "valid");
    assert_eq!(find("main:apps/journal")["kind"], "app");
    assert_eq!(find("main:apps/journal")["manifest"]["state"], "absent");
    assert_eq!(find("main:apps/readonly")["kind"], "app");
    assert_eq!(find("main:apps/readonly")["manifest"]["state"], "ignored");
    assert_eq!(
        find("main:apps/readonly")["manifest"]["issues"][0]["code"],
        "manifest_json_invalid"
    );
    let folder = find("main:apps/folder");
    assert_eq!(
        (&folder["kind"], &folder["name"]),
        (&json!("folder"), &json!("Reports"))
    );
    assert_eq!(folder["manifest"]["icon"], "folder");
    assert_eq!(find("main:apps/notes.md")["fileKind"], "markdown");
    assert_eq!(find("main:apps/logo.PNG")["fileKind"], "image");
    assert!(find("main:apps/notes.md").get("manifest").is_none());
    assert!(find("main:apps/tasks").get("size").is_none());
}

#[test]
fn a_folder_s_time_is_its_manifest_s_and_a_file_never_borrows_its_folder_s() {
    use std::time::{Duration, SystemTime};
    let h = Harness::with(|s| {
        s.file("root/a/arti.json", r#"{ "arti": 2 }"#);
        s.file("root/a/data.json", "{}");
        s.dir("root/b");
    });
    let set = |rel: &str, secs: u64| {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(h.s.path.join(rel))
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    set("root/a/arti.json", 1_790_000_000);
    set("root/a/data.json", 1_700_000_000);
    let top = h.ok("catalog.list", json!({"ref": "main:."}));
    assert_eq!(
        top["entries"][0]["modified"], "2026-09-21T14:13:20Z",
        "the manifest's time"
    );
    let inner = h.ok("catalog.list", json!({"ref": "main:a"}));
    let data = inner["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["ref"] == "main:a/data.json")
        .unwrap();
    assert_eq!(data["modified"], "2023-11-14T22:13:20Z", "its own time");
}

#[test]
fn artifact_inspect_says_a_file_s_size_and_time_and_a_folder_s_time_as_a_listing_does() {
    use std::time::{Duration, SystemTime};
    let h = Harness::with(|s| {
        s.file("root/a/arti.json", r#"{ "arti": 2 }"#);
        s.file("root/a/app.html", "<p>hello</p>");
        s.file("root/b/plan.md", "12345");
    });
    let set = |rel: &str, secs: u64| {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        std::fs::File::open(h.s.path.join(rel))
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    set("root/a/arti.json", 1_790_000_000);
    set("root/a/app.html", 1_700_000_000);
    set("root/b/plan.md", 1_600_000_000);
    set("root/b", 1_500_000_000);
    let file = h.ok("artifact.inspect", json!({"ref": "main:b/plan.md"}));
    assert_eq!(file["size"], 5);
    assert_eq!(file["modified"], "2020-09-13T12:26:40Z", "its own time");
    let app = h.ok("artifact.inspect", json!({"ref": "main:a"}));
    assert!(app.get("size").is_none(), "a folder has no size");
    assert_eq!(
        app["modified"], "2026-09-21T14:13:20Z",
        "its manifest's time"
    );
    let entry = h.ok("artifact.inspect", json!({"ref": "main:a/app.html"}));
    assert_eq!(entry["size"], 12);
    assert_eq!(entry["modified"], "2023-11-14T22:13:20Z");
    let folder = h.ok("artifact.inspect", json!({"ref": "main:b"}));
    assert_eq!(
        folder["modified"], "2017-07-14T02:40:00Z",
        "without a manifest, its own"
    );
    let listed = h.ok("catalog.list", json!({"ref": "main:."}));
    for entry in listed["entries"].as_array().unwrap() {
        let inspected = h.ok("artifact.inspect", json!({"ref": entry["ref"]}));
        assert_eq!(inspected["modified"], entry["modified"], "{}", entry["ref"]);
        assert_eq!(inspected.get("size"), entry.get("size"), "{}", entry["ref"]);
    }
}

#[test]
fn catalog_apps_lists_the_apps_directly_inside_main_apps() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/plain/readme.md", "x");
        s.file("root/apps/nested/deeper/app.html", "<p>");
        s.file("root/elsewhere/app.html", "<p>");
    });
    let listed = h.ok("catalog.apps", json!({}));
    let refs: Vec<&str> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, ["main:apps/readonly", "main:apps/tasks"]);
    assert_eq!(listed["truncated"], false);
    let empty = Harness::new().ok("catalog.apps", json!({}));
    assert_eq!(empty["entries"], json!([]), "no apps folder yet");
}

#[test]
fn catalog_search_sees_the_core_s_own_writes_at_once() {
    let h = Harness::with(|s| s.file("root/notes/a.md", "hello\n"));
    let search = |q: &str| h.ok("catalog.search", json!({"query": q, "content": true}));
    assert_eq!(search("zebra")["results"], json!([]));
    h.ok(
        "file.write",
        json!({"ref": "main:notes/a.md", "content": "a zebra\n", "baseRevision": revision_of("hello\n")}),
    );
    let found = search("ZEBRA");
    assert_eq!(found["results"][0]["ref"], "main:notes/a.md");
    assert_eq!(found["results"][0]["match"], "content");
    assert_eq!(found["results"][0]["snippet"], "a zebra");
    h.ok(
        "file.create",
        json!({"ref": "main:notes/zebra.md", "content": "x"}),
    );
    assert_eq!(
        search("zebra")["results"][0]["ref"],
        "main:notes/zebra.md",
        "a name ranks first"
    );
}

#[test]
fn catalog_search_shows_a_principal_only_what_it_may_list_and_read() {
    let h = Harness::with(|s| {
        s.file("root/notes/plan.md", "the plan\n");
        s.file("root/private/plan.md", "the plan\n");
    });
    let agent = Principal::mcp("client");
    h.d.mint(Capability {
        principal: agent.clone(),
        grants: vec![Grant::new(
            SourceId::main(),
            Rel::parse("notes").unwrap(),
            OpSet::of(&[Op::Read, Op::List]),
        )],
        hosts: Vec::new(),
        agent: None,
    });
    let found = h
        .as_(
            &agent,
            "catalog.search",
            json!({"query": "plan", "content": true}),
        )
        .unwrap();
    let refs: Vec<&str> = found["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, ["main:notes/plan.md"]);
    let (why, _) = h
        .as_(
            &Principal::mcp("nobody"),
            "catalog.search",
            json!({"query": "plan"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "a principal with no list grant");
}

#[cfg(target_os = "macos")]
#[test]
fn search_sees_a_new_file_without_waiting_for_its_snapshot_to_age() {
    // The source's stream drops the snapshot (`spec/events.md` §1).
    let h = Harness::with(|s| s.file("root/notes/one.md", "x"));
    let found = |h: &Harness| {
        h.ok("catalog.search", json!({"query": "zebra"}))["results"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(found(&h), 0);
    std::thread::sleep(std::time::Duration::from_millis(300));
    h.s.file("root/notes/zebra.md", "z");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while found(&h) == 0 {
        assert!(std::time::Instant::now() < deadline, "the snapshot stayed");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
