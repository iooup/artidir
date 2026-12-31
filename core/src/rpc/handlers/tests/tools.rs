//! `tool.call`: the bridge's tools and the agent's.

use super::*;
use crate::limits::as_usize;

#[test]
fn a_read_returns_json_as_its_exact_text_and_a_part_by_pointer() {
    let h = Harness::with(|s| {
        s.file("root/apps/n/app.html", "<p>");
        s.file(
            "root/apps/n/data/x.json",
            "{ \"a\": [1.50, 9007199254740993], \"b\": {\"c\": \"d\"} }\n",
        );
        s.file("root/apps/n/data/bad.json", "{ oops");
        s.bytes("root/apps/n/data/bin.dat", &[0xff, 0x00]);
    });
    let (guest, _) = open_guest(&h, "main:apps/n");
    let read = |args: Value| tool(&h, &guest, "arti_read", args);
    let whole = read(json!({"app": "main:apps/n", "file": "data/x.json"})).unwrap();
    assert_eq!(whole["encoding"], "json");
    assert_eq!(whole["state"], "valid");
    assert_eq!(whole["file"], "data/x.json");
    assert_eq!(whole["content"]["a"][1], json!(9007199254740993u64));
    let text = h
        .as_(&guest, "tool.call", json!({"name": "arti_read", "arguments": {"app": "main:apps/n", "file": "data/x.json", "pointer": "/a/0"}}))
        .unwrap();
    assert_eq!(text["content"], json!(1.5));
    assert_eq!(
        text["revision"], whole["revision"],
        "the whole file's revision"
    );
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tool.call", "params": {"name": "arti_read", "arguments": {"app": "main:apps/n", "file": "data/x.json", "pointer": "/a/0"}}}).to_string();
    let raw = h.d.call(&Ctx::background(), &guest, &request);
    assert!(
        raw.text().unwrap().contains("\"content\":1.50"),
        "the literal as written"
    );
    let (why, _) =
        read(json!({"app": "main:apps/n", "file": "data/x.json", "pointer": "/nope"})).unwrap_err();
    assert_eq!(why, "not_found");
    let bad = read(json!({"app": "main:apps/n", "file": "data/bad.json"})).unwrap();
    assert_eq!(
        (&bad["encoding"], &bad["state"], &bad["content"]),
        (&json!("utf8"), &json!("invalid_json"), &json!("{ oops"))
    );
    let bin = read(json!({"app": "main:apps/n", "file": "data/bin.dat"})).unwrap();
    assert_eq!(
        (&bin["encoding"], &bin["content"]),
        (&json!("base64"), &json!("/wA="))
    );
    let (why, _) = read(json!({"app": "main:apps/n", "file": "../other/x"})).unwrap_err();
    assert_eq!(why, "invalid_ref");
}

#[test]
fn read_many_stops_before_its_budget_and_a_cursor_continues() {
    let big = "x".repeat(as_usize::READ_MANY_MAX_BYTES / 3);
    let h = Harness::with(|s| {
        s.file("root/apps/n/app.html", "<p>");
        for i in 0..4 {
            s.file(&format!("root/apps/n/data/{i}.md"), &big);
        }
    });
    let (guest, _) = open_guest(&h, "main:apps/n");
    let first = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": "main:apps/n", "glob": "data/*.md"}),
    )
    .unwrap();
    assert_eq!(first["files"].as_array().unwrap().len(), 2);
    assert_eq!(first["truncated"], true);
    let cursor = first["cursor"].clone();
    let rest = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": "main:apps/n", "glob": "data/*.md", "cursor": cursor}),
    )
    .unwrap();
    let files: Vec<&str> = rest["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["data/2.md", "data/3.md"]);
    assert!(rest.get("cursor").is_none());
}

/// `arti_read_many` asks what its files' app is, and compiles each schema,
/// once for the whole answer, however many files it reads; each file is
/// still judged, read in its open folder and never from the root.
#[test]
fn read_many_reads_its_app_and_compiles_each_schema_once_for_all_its_files() {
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
    let (guest, _) = open_guest(&h, "main:apps/tasks");
    let cost = || {
        let before = (
            crate::schema::compiled(),
            crate::catalog::classified(),
            crate::fsroot::opened_from_root(),
        );
        let read = tool(
            &h,
            &guest,
            "arti_read_many",
            json!({"app": "main:apps/tasks", "glob": "data/cards/*.json"}),
        )
        .unwrap();
        let after = (
            crate::schema::compiled(),
            crate::catalog::classified(),
            crate::fsroot::opened_from_root(),
        );
        (
            read,
            (after.0 - before.0, after.1 - before.1, after.2 - before.2),
        )
    };
    let (read, few) = cost();
    assert_eq!(read["files"].as_array().unwrap().len(), 3);
    for n in 3..29 {
        h.s.file(&card(n), "{ \"version\": 1 }");
    }
    h.s.file(&card(29), "{ \"version\": 2 }");
    let (read, many) = cost();
    let files = read["files"].as_array().unwrap();
    assert_eq!(files.len(), 30);
    assert_eq!(
        many, few,
        "schemas compiled, folders classified, and files opened from the root: for 30 files as for 3"
    );
    let mismatched: Vec<&str> = files
        .iter()
        .filter(|f| f["state"] == "schema_mismatch")
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(mismatched, ["data/cards/29.json"], "each file is judged");
    assert_eq!(
        files.iter().filter(|f| f["state"] == "valid").count(),
        29,
        "and the rest conform"
    );
}

/// A page's save into its `data/` asks what a folder is once for its app
/// and once for each folder above it, which the walk reads for an entry
/// that names the file (`spec/capabilities.md` §1), deep in it as at its
/// top, and a list given to its app adds nothing: no write reads the
/// lists (`spec/capabilities.md` §5).
#[test]
fn a_save_asks_what_each_folder_is_once_whatever_the_lists_given() {
    let mut costs = Vec::new();
    for given in [true, false] {
        let h = Harness::with(|s| {
            s.file("root/apps/room/app.html", "<p>");
            s.file(
                "root/apps/room/arti.json",
                r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
            );
        });
        if given {
            h.ok(
                "consent.catalog",
                json!({"ref": "main:apps/room", "name": "waiting", "granted": true}),
            );
        }
        let (guest, _) = open_guest(&h, "main:apps/room");
        let cost = |file: &str| {
            let before = crate::catalog::classified();
            let saved = tool(
                &h,
                &guest,
                "arti_save",
                json!({"app": "main:apps/room", "file": file, "text": "{}", "baseRevision": null}),
            )
            .unwrap();
            assert_eq!(saved["file"], file);
            crate::catalog::classified() - before
        };
        let shallow = cost("data/a.json");
        assert_eq!(cost("data/a/b/c/d/e.json"), shallow, "given: {given}");
        costs.push(shallow);
    }
    // `apps/room`, then `apps` and the top above it.
    assert_eq!(costs, [3, 3], "a list given adds nothing");
}

#[test]
fn list_matches_a_glob_in_the_app_folder_and_open_names_the_ref() {
    let h = Harness::with(|s| {
        s.file("root/apps/n/app.html", "<p>");
        s.file("root/apps/n/attachments/a.png", "x");
        s.file("root/apps/n/attachments/deep/b.png", "x");
        s.file("root/apps/n/data/c.json", "{}");
    });
    let (guest, _) = open_guest(&h, "main:apps/n");
    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": "main:apps/n", "glob": "attachments/**"}),
    )
    .unwrap();
    let mut files: Vec<&str> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["file"].as_str().unwrap())
        .collect();
    files.sort_unstable();
    assert_eq!(
        files,
        [
            "attachments",
            "attachments/a.png",
            "attachments/deep",
            "attachments/deep/b.png"
        ]
    );
    let all = tool(&h, &guest, "arti_list", json!({"app": "main:apps/n"})).unwrap();
    assert_eq!(all["entries"].as_array().unwrap().len(), 7);
    let opened = tool(
        &h,
        &guest,
        "arti_open",
        json!({"app": "main:apps/n", "file": "data/c.json"}),
    )
    .unwrap();
    assert_eq!(opened["ref"], "main:apps/n/data/c.json");
    let (why, _) = tool(
        &h,
        &Principal::mcp("c"),
        "arti_open",
        json!({"app": "main:apps/n", "file": "app.html"}),
    )
    .unwrap_err();
    assert_eq!(why, "unsupported", "only the desktop host opens");
}

#[test]
fn a_guest_names_only_its_own_app_even_one_nested_in_its_folder() {
    let h = Harness::with(|s| {
        s.file("root/apps/outer/app.html", "<p>");
        s.file("root/apps/outer/data/inner/app.html", "<p>");
        s.file("root/apps/outer/data/inner/data/x.md", "x");
    });
    let (guest, _) = open_guest(&h, "main:apps/outer");
    let own = tool(
        &h,
        &guest,
        "arti_read",
        json!({"app": "main:apps/outer", "file": "data/inner/data/x.md"}),
    );
    assert!(own.is_ok(), "it reads the nested app's files as its own");
    let (why, _) = tool(
        &h,
        &guest,
        "arti_read",
        json!({"app": "main:apps/outer/data/inner", "file": "data/x.md"}),
    )
    .unwrap_err();
    assert_eq!(why, "forbidden", "but never names another app");
}

#[test]
fn an_agent_s_check_and_inspect_read_inside_the_folder_alone_and_a_guest_has_neither() {
    let h = Harness::with(|s| {
        apps(s);
        // The entry links out of its app folder to a page that would warn.
        s.file(
            "root/notes/page.html",
            "<!doctype html><script>indexedDB.open('x')</script>",
        );
        s.symlink("root/apps/linked/app.html", "../../notes/page.html");
    });
    let agent =
        h.d.mint_mcp(
            &Ctx::background(),
            "c",
            &crate::rpc::McpGrants {
                read: vec!["main:apps".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let checked = tool(&h, &agent, "arti_check", json!({"ref": "main:apps"})).unwrap();
    assert_eq!(checked["results"][0]["root"], "main:apps");
    assert!(
        !checked.to_string().contains("uses_web_storage"),
        "nothing outside the folder is read: {checked}"
    );
    let inspected = tool(
        &h,
        &agent,
        "arti_inspect",
        json!({"ref": "main:apps/linked"}),
    )
    .unwrap();
    assert_eq!(inspected["issues"], json!([]), "{inspected}");
    let readonly = tool(
        &h,
        &agent,
        "arti_inspect",
        json!({"ref": "main:apps/readonly"}),
    )
    .unwrap();
    assert_eq!(readonly["issues"][0]["code"], "manifest_json_invalid");

    let (guest, _) = open_guest(&h, "main:apps/tasks");
    for name in ["arti_check", "arti_inspect"] {
        let (why, _) = tool(&h, &guest, name, json!({"ref": "main:apps/tasks"})).unwrap_err();
        assert_eq!(why, "forbidden", "{name}");
    }
}

/// A read stopped at any of its steps answers that it stopped
/// (`spec/limits.md`, `GuestRequestMaxSecs`): a file whose schema the stop
/// kept from being read is never told `valid`.
#[test]
fn a_read_stopped_at_any_step_answers_that_it_stopped() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/board.json", "{ \"version\": 2 }");
    });
    let (guest, _) = open_guest(&h, "main:apps/tasks");
    let one = json!({"app": "main:apps/tasks", "file": "data/board.json"});
    let many = json!({"app": "main:apps/tasks", "files": ["data/board.json"]});
    for (name, arguments) in [("arti_read", one), ("arti_read_many", many)] {
        let params = json!({"name": name, "arguments": arguments});
        let whole =
            stopped_at_each_step(name, |ctx| answered(&h, ctx, &guest, "tool.call", &params));
        assert!(
            whole["result"].to_string().contains("schema_mismatch"),
            "{name}: {whole}"
        );
    }
}

/// An app's file changed by `arti_update_app`, stopped at any of its steps,
/// says that it stopped (`spec/limits.md`, `GuestRequestMaxSecs`) and has
/// written nothing, so its caller, asking again, is answered; or it is
/// answered whole, with the file written and in history once
/// (`spec/refs-and-storage.md` §5): the app's issues are read for the
/// answer after the write, and no stop falls there.
#[test]
fn an_app_update_stopped_at_any_step_wrote_nothing_or_is_answered() {
    const ENTRY: &str = "root/apps/tasks/app.html";
    const ADDED: &str = "root/apps/tasks/about.html";
    const OLD: &str = "<p>";
    const NEXT: &str = "<p>next";
    let h = Harness::with(apps);
    let agent =
        h.d.mint_mcp(
            &Ctx::background(),
            "u",
            &crate::rpc::McpGrants {
                read: vec!["main:apps".into()],
                apps: vec!["main:apps/tasks".into()],
                code: vec!["main:apps/tasks".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let updates = [
        (
            "a replace",
            "main:apps/tasks/app.html",
            json!({"app": "main:apps/tasks", "text": NEXT, "baseRevision": revision_of(OLD)}),
        ),
        (
            "a create",
            "main:apps/tasks/about.html",
            json!({"app": "main:apps/tasks", "file": "about.html", "text": NEXT, "baseRevision": null}),
        ),
    ];
    for (what, written, arguments) in &updates {
        let params = json!({"name": "arti_update_app", "arguments": arguments});
        let recorded = || {
            let listed = h.ok("history.list", json!({"ref": written, "limit": 1000}));
            listed["entries"].as_array().unwrap().len()
        };
        let files = || (h.s.text(ENTRY), h.s.text(ADDED));
        let whole = stopped_at_each_step(what, |ctx| {
            h.s.file(ENTRY, OLD);
            let _ = std::fs::remove_file(h.s.path.join(ADDED));
            let (scene, before) = (files(), recorded());
            let answer = answered(&h, ctx, &agent, "tool.call", &params);
            if answer.get("error").is_some() {
                assert_eq!(
                    (files(), recorded()),
                    (scene, before),
                    "{what} answered {answer} and wrote something"
                );
                let again = answered(&h, &Ctx::background(), &agent, "tool.call", &params);
                assert!(
                    again.get("result").is_some(),
                    "{what}, asked again: {again}"
                );
            } else {
                assert_ne!(files(), scene, "{what} answered {answer}");
                assert_eq!(recorded(), before + 1, "{what} answered {answer}");
            }
            answer
        });
        assert!(whole.get("result").is_some(), "{what}: {whole}");
    }
}
