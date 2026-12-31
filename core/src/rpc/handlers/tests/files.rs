//! `file.read`, `file.write`, `file.create`, `file.delete`, and history:
//! the exact bytes, the digest guard, the content check, and what a
//! refusal says.

use super::*;
use crate::fsroot::away::{self, Asked};
use crate::limits::as_usize;

#[test]
fn file_read_returns_the_exact_bytes_and_their_revision() {
    // Case A-001.
    let h = Harness::with(|s| s.file("root/notes/hello.md", "hello\n"));
    let result = h.ok("file.read", json!({"ref": "main:notes/hello.md"}));
    assert_eq!(
        result,
        json!({"ref": "main:notes/hello.md", "revision": revision_of("hello\n"), "size": 6, "encoding": "utf8", "content": "hello\n"})
    );
    let asked = h.ok(
        "file.read",
        json!({"ref": "main:notes/hello.md", "encoding": "base64"}),
    );
    assert_eq!(
        (asked["encoding"].as_str(), asked["content"].as_str()),
        (Some("base64"), Some("aGVsbG8K"))
    );
}

#[test]
fn bytes_that_are_not_utf8_come_back_as_base64() {
    let h = Harness::with(|s| s.bytes("root/blob.bin", &[0xff, 0x00, 0x61]));
    let result = h.ok("file.read", json!({"ref": "main:blob.bin"}));
    assert_eq!(result["encoding"], "base64");
    assert_eq!(result["content"], "/wBh");
    assert_eq!(result["size"], 3);
}

#[test]
fn a_file_kept_in_the_cloud_comes_for_the_one_read_of_it_and_for_no_other() {
    let h = Harness::with(|s| {
        s.file("root/apps/n/app.html", "<p>");
        for name in ["a", "b", "c"] {
            s.file(&format!("root/apps/n/{name}.md"), name);
        }
        s.file("root/private.md", "private");
        s.symlink("root/apps/n/out.md", "../../private.md");
        s.bytes("root/big.bin", &vec![b'a'; as_usize::READ_MAX_BYTES + 1]);
    });
    let at = |rel: &str| h.s.root_path().join(rel);
    let sent = [
        "apps/n/a.md",
        "apps/n/b.md",
        "apps/n/c.md",
        "private.md",
        "big.bin",
    ];
    for rel in sent {
        away::send(&at(rel), Asked::Comes);
    }
    let detail = |(why, data): (String, Value)| (why, data["detail"].as_str().map(str::to_owned));
    let not_here = ("unavailable".to_owned(), Some("not_downloaded".to_owned()));
    let asked = json!({"ref": "main:apps/n/a.md", "download": true});
    assert_eq!(
        detail(h.fails("file.read", asked.clone())),
        not_here,
        "a host that allows none"
    );

    let h = Harness {
        d: h.d.with_downloads(),
        s: h.s,
    };
    let at = |rel: &str| h.s.root_path().join(rel);
    let away = || {
        sent.iter()
            .copied()
            .filter(|rel| away::is(&at(rel)))
            .collect::<Vec<_>>()
    };
    let (guest, _) = open_guest(&h, "main:apps/n");
    let read = |file: &str| {
        tool(
            &h,
            &guest,
            "arti_read",
            json!({"app": "main:apps/n", "file": file}),
        )
    };
    // What looks at many files, or at one nobody opened, brings none.
    assert_eq!(
        detail(h.fails("file.read", json!({"ref": "main:apps/n/a.md"}))),
        not_here
    );
    let many = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": "main:apps/n", "glob": "*.md"}),
    )
    .unwrap();
    assert_eq!(
        many["files"][0],
        json!({"file": "a.md", "error": "unavailable", "detail": "not_downloaded"})
    );
    // Nor a read that may not have it, or could not carry it.
    assert_eq!(read("out.md").unwrap_err().0, "forbidden");
    assert_eq!(
        h.fails(
            "file.read",
            json!({"ref": "main:big.bin", "download": true})
        )
        .0,
        "too_large"
    );
    assert_eq!(away(), sent, "none was asked for");

    assert_eq!(h.ok("file.read", asked)["content"], "a");
    assert_eq!(read("b.md").unwrap()["content"], "b");
    assert_eq!(away(), sent[2..], "each alone");
    for rel in sent {
        away::arrive(&at(rel));
    }
}

#[test]
fn file_read_says_why_it_cannot() {
    let h = Harness::with(|s| {
        s.dir("root/folder");
        s.symlink("root/notes/escape.md", "/etc/hosts");
        let big = vec![b'a'; as_usize::READ_MAX_BYTES + 1];
        s.bytes("root/notes/big.bin", &big);
    });
    let (why, data) = h.fails("file.read", json!({"ref": "main:gone.md"}));
    assert_eq!(
        (why.as_str(), &data["ref"]),
        ("not_found", &json!("main:gone.md"))
    );
    let (why, _) = h.fails("file.read", json!({"ref": "main:folder"}));
    assert_eq!(why, "unsupported");
    // Case A-003.
    let (why, data) = h.fails("file.read", json!({"ref": "main:notes/escape.md"}));
    assert_eq!(
        (why.as_str(), &data["op"], &data["detail"]),
        ("forbidden", &json!("read"), &json!("link"))
    );
    // Case A-007.
    let (why, data) = h.fails("file.read", json!({"ref": "main:notes/big.bin"}));
    assert_eq!(
        (why.as_str(), &data["cap"], &data["limit"], &data["actual"]),
        (
            "too_large",
            &json!("ReadMaxBytes"),
            &json!(READ_MAX_BYTES),
            &json!(READ_MAX_BYTES + 1)
        ),
        "the cap by the name spec/limits.md gives it"
    );
    let (why, data) = h.fails("file.read", json!({"ref": "gone:a.md"}));
    assert_eq!(
        (why.as_str(), &data["source"]),
        ("unavailable", &json!("gone"))
    );
}

#[test]
fn file_write_needs_the_current_revision() {
    let h = Harness::with(|s| s.file("root/notes/hello.md", "hello\n"));
    // Case A-004.
    let stale = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let (why, data) = h.fails(
        "file.write",
        json!({"ref": "main:notes/hello.md", "content": "mine\n", "baseRevision": stale}),
    );
    assert_eq!(why, "conflict");
    assert_eq!(
        data["current"],
        json!({"revision": revision_of("hello\n"), "content": "hello\n"})
    );
    assert_eq!(h.s.text("root/notes/hello.md").unwrap(), "hello\n");
    // Case A-005.
    let base = h.ok("file.read", json!({"ref": "main:notes/hello.md"}))["revision"].clone();
    let written = h.ok(
        "file.write",
        json!({"ref": "main:notes/hello.md", "content": "updated\n", "baseRevision": base}),
    );
    assert_eq!(
        written,
        json!({"ref": "main:notes/hello.md", "revision": revision_of("updated\n")})
    );
    assert_eq!(h.s.text("root/notes/hello.md").unwrap(), "updated\n");
}

#[test]
fn content_may_arrive_as_base64() {
    let h = Harness::with(|s| s.file("root/a.bin", "x"));
    let written = h.ok("file.write", json!({"ref": "main:a.bin", "content": "/wBh", "encoding": "base64", "baseRevision": revision_of("x")}));
    assert_eq!(
        written["revision"],
        Revision::of(&[0xff, 0x00, 0x61]).to_string()
    );
    let (why, data) = h.fails("file.write", json!({"ref": "main:a.bin", "content": "not base64!", "encoding": "base64", "baseRevision": revision_of("x")}));
    assert_eq!(
        (why.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/content"))
    );
    // A conflict answers in the request's encoding.
    let (why, data) = h.fails("file.write", json!({"ref": "main:a.bin", "content": "", "encoding": "base64", "baseRevision": revision_of("x")}));
    assert_eq!(why, "conflict");
    assert_eq!(data["current"]["content"], "/wBh");
    let (_, data) = h.fails(
        "file.write",
        json!({"ref": "main:a.bin", "content": "", "baseRevision": revision_of("x")}),
    );
    assert_eq!(
        data["current"].get("content"),
        None,
        "not UTF-8, so no text content"
    );
}

#[test]
fn file_create_never_replaces_and_respects_the_write_cap() {
    let h = Harness::with(|s| s.file("root/notes/hello.md", "hello\n"));
    // Case A-006.
    let (why, data) = h.fails(
        "file.create",
        json!({"ref": "main:notes/hello.md", "content": "clobber\n"}),
    );
    assert_eq!(
        (why.as_str(), &data["ref"]),
        ("exists", &json!("main:notes/hello.md"))
    );
    assert_eq!(h.s.text("root/notes/hello.md").unwrap(), "hello\n");
    // Case A-008.
    let huge = "a".repeat(as_usize::WRITE_MAX_BYTES + 1);
    let (why, data) = h.fails(
        "file.create",
        json!({"ref": "main:notes/huge.txt", "content": huge}),
    );
    assert_eq!(
        (why.as_str(), &data["cap"]),
        ("too_large", &json!("WriteMaxBytes"))
    );
    assert!(!h.s.exists("root/notes/huge.txt"));
    let created = h.ok(
        "file.create",
        json!({"ref": "main:notes/new.md", "content": "new\n"}),
    );
    assert_eq!(
        created,
        json!({"ref": "main:notes/new.md", "revision": revision_of("new\n")})
    );
    let (why, _) = h.fails(
        "file.create",
        json!({"ref": "main:nowhere/new.md", "content": "x"}),
    );
    assert_eq!(why, "not_found", "parents are not created");
}

#[test]
fn file_delete_needs_the_current_revision() {
    let h = Harness::with(|s| s.file("root/a.md", "hello\n"));
    let stale = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let (why, data) = h.fails(
        "file.delete",
        json!({"ref": "main:a.md", "baseRevision": stale}),
    );
    assert_eq!(why, "conflict");
    assert_eq!(
        data["current"],
        json!({"revision": revision_of("hello\n")}),
        "a delete conflict carries no content"
    );
    assert_eq!(
        h.ok(
            "file.delete",
            json!({"ref": "main:a.md", "baseRevision": revision_of("hello\n")})
        ),
        json!({})
    );
    assert!(!h.s.exists("root/a.md"));
}

#[test]
fn history_keeps_deleted_bytes_and_restores_them() {
    // Case A-038.
    let h = Harness::with(|s| s.file("root/notes/hello.md", "hello\n"));
    let rev = h.ok("file.read", json!({"ref": "main:notes/hello.md"}))["revision"].clone();
    h.ok(
        "file.delete",
        json!({"ref": "main:notes/hello.md", "baseRevision": rev}),
    );
    let listed = h.ok("history.list", json!({"ref": "main:notes/hello.md"}));
    assert_eq!(
        listed["entries"],
        json!([{
            "at": "2026-09-28T00:00:00Z", "ref": "main:notes/hello.md", "op": "delete",
            "principal": "shell", "before": rev, "available": true, "history": "kept"
        }])
    );
    let restored = h.ok(
        "history.restore",
        json!({"ref": "main:notes/hello.md", "revision": rev}),
    );
    assert_eq!(
        restored,
        json!({"ref": "main:notes/hello.md", "revision": rev})
    );
    assert_eq!(h.s.text("root/notes/hello.md").unwrap(), "hello\n");
    let ops: Vec<String> = h.ok("history.list", json!({"ref": "main:notes/hello.md"}))["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["op"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ops.len(), 2);
    assert!(ops.contains(&"restore".to_owned()) && ops.contains(&"delete".to_owned()));
    let (why, data) = h.fails(
        "history.restore",
        json!({"ref": "main:notes/hello.md", "revision": revision_of("never")}),
    );
    assert_eq!(
        (why.as_str(), &data["detail"]),
        ("not_found", &json!("not_recorded"))
    );
    let recent = h.ok("history.list", json!({"limit": 1}));
    assert_eq!(recent["entries"].as_array().unwrap().len(), 1);
}

#[test]
fn a_narrower_principal_is_held_to_what_it_opened() {
    // Case A-017 through the dispatcher, with a guest's contract minted by
    // hand.
    let h = Harness::with(|s| {
        s.file("root/notes/hello.md", "hello\n");
        s.file("root/apps/tasks/attachments/readme.md", "attachment\n");
        s.symlink(
            "root/apps/tasks/attachments/leak.md",
            "../../../notes/hello.md",
        );
        s.dir("root/apps/tasks/data");
    });
    let guest = Principal::guest("g1");
    let main = SourceId::main();
    h.d.mint(Capability {
        principal: guest.clone(),
        grants: vec![
            Grant::new(
                main.clone(),
                Rel::parse("apps/tasks").unwrap(),
                OpSet::of(&[Op::Read, Op::List, Op::Watch]),
            ),
            Grant::new(
                main,
                Rel::parse("apps/tasks/data").unwrap(),
                OpSet::of(&[Op::Write, Op::Create, Op::Delete]),
            ),
        ],
        hosts: Vec::new(),
        agent: None,
    });
    let read = h
        .as_(
            &guest,
            "file.read",
            json!({"ref": "main:apps/tasks/attachments/readme.md"}),
        )
        .unwrap();
    assert_eq!(read["content"], "attachment\n");
    let (why, _) = h
        .as_(
            &guest,
            "file.read",
            json!({"ref": "main:apps/tasks/attachments/leak.md"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden");
    let (why, _) = h
        .as_(
            &guest,
            "file.create",
            json!({"ref": "main:apps/tasks/x.md", "content": "x"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "writes stay in data/");
    let created = h
        .as_(
            &guest,
            "file.create",
            json!({"ref": "main:apps/tasks/data/x.md", "content": "x"}),
        )
        .unwrap();
    assert_eq!(created["ref"], "main:apps/tasks/data/x.md");
    // A guest's listing holds only what it may list.
    let listed = h
        .as_(
            &guest,
            "catalog.list",
            json!({"ref": "main:apps/tasks/attachments"}),
        )
        .unwrap();
    let names: Vec<&str> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["readme.md"],
        "a link that reaches outside its contract is left out, with the size and date of what it reaches"
    );
    let history = h.ok("history.list", json!({"ref": "main:apps/tasks/data/x.md"}));
    assert_eq!(history["entries"][0]["principal"], "guest");
    h.d.revoke(&guest);
    let (why, _) = h
        .as_(
            &guest,
            "file.read",
            json!({"ref": "main:apps/tasks/attachments/readme.md"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "revoked at once");
}

#[test]
fn writes_to_json_in_an_app_s_data_are_checked_for_every_principal() {
    let h = Harness::with(apps);
    let board = "main:apps/tasks/data/board.json";
    let base = revision_of("{ \"version\": 1 }");
    let (reason, data) = h.fails(
        "file.write",
        json!({"ref": board, "content": "{oops", "baseRevision": base}),
    );
    assert_eq!(
        (reason.as_str(), &data["offset"]),
        ("invalid_json", &json!(1))
    );
    let (reason, data) = h.fails(
        "file.write",
        json!({"ref": board, "content": "{ \"version\": 2 }", "baseRevision": base}),
    );
    assert_eq!(reason, "schema_violation");
    assert_eq!(
        (&data["pointer"], &data["keyword"]),
        (&json!("/version"), &json!("const"))
    );
    assert_eq!(
        h.s.text("root/apps/tasks/data/board.json").unwrap(),
        "{ \"version\": 1 }"
    );
    h.ok(
        "file.write",
        json!({"ref": board, "content": "{ \"version\": 1, \"x\": [] }", "baseRevision": base}),
    );
    // A stale base with valid content is a conflict; the check comes first.
    let (reason, _) = h.fails(
        "file.write",
        json!({"ref": board, "content": "{ \"version\": 2 }", "baseRevision": base}),
    );
    assert_eq!(reason, "schema_violation", "step 2 runs before step 4");
    let (reason, _) = h.fails(
        "file.write",
        json!({"ref": board, "content": "{ \"version\": 1 }", "baseRevision": base}),
    );
    assert_eq!(reason, "conflict");
}

#[test]
fn a_create_is_checked_before_any_folder_is_made() {
    let h = Harness::with(apps);
    let (reason, _) = h.fails(
        "file.create",
        json!({"ref": "main:apps/tasks/data/new.json", "content": "nope"}),
    );
    assert_eq!(reason, "invalid_json");
    assert!(!h.s.exists("root/apps/tasks/data/new.json"));
    h.ok(
        "file.create",
        json!({"ref": "main:apps/tasks/data/new.json", "content": "[]"}),
    );
}

#[test]
fn json_in_the_data_of_an_app_whose_manifest_is_ignored_is_read_only() {
    let h = Harness::with(apps);
    let (reason, data) = h.fails(
        "file.write",
        json!({"ref": "main:apps/readonly/data/state.json", "content": "{}", "baseRevision": revision_of("{}")}),
    );
    assert_eq!(
        (reason.as_str(), &data["op"], &data["detail"]),
        ("forbidden", &json!("write"), &json!("read_only"))
    );
    let (reason, data) = h.fails(
        "file.delete",
        json!({"ref": "main:apps/readonly/data/state.json", "baseRevision": revision_of("{}")}),
    );
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("read_only"))
    );
    assert!(h.s.exists("root/apps/readonly/data/state.json"));
    h.ok(
        "file.write",
        json!({"ref": "main:apps/readonly/data/notes.md", "content": "y", "baseRevision": revision_of("x")}),
    );
}

/// A refusal says why (`spec/api.md` §5): `read_only` where an app keeps
/// the file so for every caller — its manifest is ignored — whatever the
/// caller's grants, and `not_granted` where the grants alone fall short.
#[test]
fn a_refusal_says_whether_the_grants_or_the_app_keep_the_file() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/notes/hello.md", "hello");
    });
    let ctx = Ctx::background();
    let editor =
        h.d.mint_mcp(
            &ctx,
            "e",
            &crate::rpc::McpGrants {
                edit: vec!["main:apps".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let save = |app: &str, file: &str, text: &str, base: &str| {
        h.as_(
            &editor,
            "tool.call",
            json!({"name": "arti_save", "arguments": {"app": app, "file": file, "text": text, "baseRevision": base}}),
        )
    };
    let (why, data) = save(
        "main:apps/readonly",
        "data/notes.md",
        "y",
        &revision_of("x"),
    )
    .unwrap_err();
    assert_eq!(
        (why.as_str(), &data["detail"]),
        ("forbidden", &json!("read_only")),
        "its manifest is ignored, so its data is read-only for agents"
    );
    save(
        "main:apps/tasks",
        "data/board.json",
        "{ \"version\": 1 }",
        &revision_of("{ \"version\": 1 }"),
    )
    .unwrap();
    let (why, data) = h
        .as_(&editor, "file.read", json!({"ref": "main:notes/hello.md"}))
        .unwrap_err();
    assert_eq!(
        (why.as_str(), &data["detail"]),
        ("forbidden", &json!("not_granted"))
    );
    let stranger =
        h.d.mint_mcp(&ctx, "s", &crate::rpc::McpGrants::default())
            .unwrap();
    let (why, data) = h
        .as_(
            &stranger,
            "file.write",
            json!({"ref": "main:apps/readonly/data/notes.md", "content": "y", "baseRevision": revision_of("x")}),
        )
        .unwrap_err();
    assert_eq!(
        (why.as_str(), &data["detail"]),
        ("forbidden", &json!("not_granted")),
        "a caller that may not read the file learns nothing of its app"
    );
    let put = |r: &str| {
        let cli =
            h.d.mint_cli(
                &ctx,
                &crate::rpc::CliGrants {
                    put: Some(r.to_owned()),
                    ..crate::rpc::CliGrants::default()
                },
            )
            .unwrap();
        h.as_(&cli, "file.create", json!({"ref": r, "content": "{}"}))
    };
    let (why, data) = put("main:apps/readonly/data/new.json").unwrap_err();
    assert_eq!(
        (why.as_str(), &data["detail"]),
        ("forbidden", &json!("read_only"))
    );
    let (why, data) = put("main:apps/tasks/new.json").unwrap_err();
    assert_eq!(
        (why.as_str(), &data["detail"]),
        ("forbidden", &json!("not_granted")),
        "outside data/"
    );
    let (why, data) = h
        .as_(
            &Principal::guest("g"),
            "app.state",
            json!({"ref": "main:apps/tasks"}),
        )
        .unwrap_err();
    assert_eq!(
        (why.as_str(), &data["detail"]),
        ("forbidden", &json!("not_granted")),
        "a method its principal may not call"
    );
}

#[test]
fn a_symlink_cannot_carry_a_write_past_the_schema_of_the_file_it_reaches() {
    let h = Harness::with(|s| {
        apps(s);
        s.symlink("root/apps/tasks/data/alias.json", "board.json");
    });
    let (reason, _) = h.fails(
        "file.write",
        json!({"ref": "main:apps/tasks/data/alias.json", "content": "{ \"version\": 7 }", "baseRevision": revision_of("{ \"version\": 1 }")}),
    );
    assert_eq!(reason, "schema_violation");
    assert_eq!(
        h.s.text("root/apps/tasks/data/board.json").unwrap(),
        "{ \"version\": 1 }"
    );
}

#[test]
fn a_response_is_one_line_even_when_it_carries_a_pretty_json_file() {
    // Newline-delimited transports frame one response per line
    // (`spec/api.md` §1); a JSON file's exact text keeps only its meaning.
    let h = Harness::with(|s| {
        apps(s);
        s.file(
            "root/apps/tasks/data/board.json",
            "{\n  \"version\": 1,\r\n  \"note\": \"a\\nb\"\n}\n",
        );
    });
    let agent =
        h.d.mint_mcp(
            &Ctx::background(),
            "c",
            &crate::rpc::McpGrants {
                apps: vec!["main:apps/tasks".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tool.call", "params": {
        "name": "arti_read", "arguments": {"app": "main:apps/tasks", "file": "data/board.json"}}})
    .to_string();
    let response = h.d.call(&Ctx::background(), &agent, &request);
    let text = response.text().unwrap();
    assert!(!text.contains(['\n', '\r']), "{text}");
    let value: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        value["result"]["content"],
        json!({"version": 1, "note": "a\nb"})
    );
    assert!(
        text.find("\"version\"").unwrap() < text.find("\"note\"").unwrap(),
        "key order kept"
    );
}

#[test]
fn a_conflict_answers_in_the_form_the_save_used() {
    // C-013 (`spec/api.md` §5): a JSON value as the file's exact text for
    // `data`, a string for `text`, base64 for `base64` — or no content
    // when the file cannot take that form — and the response on one line.
    let pretty = "{\n  \"z\": 1.50,\r\n  \"a\": 12345678901234567890\n}\n";
    let h = Harness::with(|s| {
        s.file("root/apps/n/app.html", "<p>");
        s.file("root/apps/n/data/x.json", pretty);
        s.file("root/apps/n/data/t.md", "text\n");
        s.bytes("root/apps/n/data/b.bin", &[0xff, 0x00]);
    });
    let (guest, _) = open_guest(&h, "main:apps/n");
    let stale = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let save = |file: &str, form: &str, value: Value| -> (String, Value) {
        let mut arguments = json!({"app": "main:apps/n", "file": file, "baseRevision": stale});
        arguments[form] = value;
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tool.call",
            "params": {"name": "arti_save", "arguments": arguments}})
        .to_string();
        let response = h.d.call(&Ctx::background(), &guest, &request);
        let text = response.text().unwrap().to_owned();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["error"]["data"]["reason"], "conflict", "{text}");
        (text, value["error"]["data"]["current"].clone())
    };

    let (text, current) = save("data/x.json", "data", json!({}));
    assert_eq!(current["revision"], revision_of(pretty));
    assert_eq!(
        current["content"],
        json!({"z": 1.5, "a": 12345678901234567890u64}),
        "the value, not its text"
    );
    assert!(!text.contains(['\n', '\r']), "one line: {text}");
    let z = text.find("\"z\": 1.50,").expect(&text);
    assert!(
        z < text.find("\"a\": 12345678901234567890").unwrap(),
        "key order and literals kept: {text}"
    );
    assert_eq!(
        save("data/x.json", "text", json!("{}")).1["content"],
        pretty
    );
    assert_eq!(
        save("data/x.json", "base64", json!("e30=")).1["content"],
        json!(crate::rpc::codec::base64(pretty.as_bytes()))
    );
    assert_eq!(save("data/b.bin", "base64", json!("")).1["content"], "/wA=");
    assert_eq!(
        save("data/t.md", "base64", json!("")).1["content"],
        "dGV4dAo=",
        "base64 even for text"
    );
    assert_eq!(
        save("data/t.md", "data", json!({})).1,
        json!({"revision": revision_of("text\n")}),
        "not JSON, so no value"
    );
    assert_eq!(
        save("data/b.bin", "text", json!("")).1,
        json!({"revision": Revision::of(&[0xff, 0x00]).to_string()}),
        "not UTF-8, so no text"
    );

    // `arti_update_app` answers in its own form too.
    let agent =
        h.d.mint_mcp(
            &Ctx::background(),
            "c",
            &crate::rpc::McpGrants {
                apps: vec!["main:apps/n".into()],
                code: vec!["main:apps/n".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let update = |form: &str| {
        let mut arguments = json!({"app": "main:apps/n", "baseRevision": stale});
        arguments[form] = json!("");
        let (why, data) = tool(&h, &agent, "arti_update_app", arguments).unwrap_err();
        assert_eq!(why, "conflict");
        data["current"]["content"].clone()
    };
    assert_eq!(update("base64"), "PHA+");
    assert_eq!(update("text"), "<p>");
}

#[test]
fn a_conflict_shows_an_agent_no_more_than_mcp_read_max_bytes() {
    // `spec/api.md` §5: what `arti_read` would refuse a model, a conflict
    // does not hand it either; a guest still gets up to `WriteMaxBytes`.
    let cap = as_usize::MCP_READ_MAX_BYTES;
    let h = Harness::with(|s| {
        s.file("root/apps/n/app.html", "<p>");
        s.file("root/apps/n/data/edge.txt", &"e".repeat(cap));
        s.file("root/apps/n/data/over.txt", &"o".repeat(cap + 1));
    });
    let agent =
        h.d.mint_mcp(
            &Ctx::background(),
            "c",
            &crate::rpc::McpGrants {
                apps: vec!["main:apps/n".into()],
                edit: vec!["main:apps/n".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let (guest, _) = open_guest(&h, "main:apps/n");
    let stale = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let content = |who: &Principal, file: &str| -> Option<usize> {
        let (why, data) = tool(
            &h,
            who,
            "arti_save",
            json!({"app": "main:apps/n", "file": file, "text": "x", "baseRevision": stale}),
        )
        .unwrap_err();
        assert_eq!(why, "conflict");
        assert!(
            data["current"]["revision"].is_string(),
            "the revision still"
        );
        data["current"]["content"].as_str().map(str::len)
    };
    assert_eq!(content(&agent, "data/edge.txt"), Some(cap));
    assert_eq!(content(&agent, "data/over.txt"), None, "above the cap");
    assert_eq!(content(&guest, "data/over.txt"), Some(cap + 1), "a guest's");
}

/// What the system refuses — the file's permissions here, a read-only
/// volume or macOS's privacy settings elsewhere — is `unavailable` with
/// `denied` and the Ref, never a bug's `internal` (`spec/api.md` §5).
#[test]
fn a_refusal_of_the_system_is_unavailable_and_never_internal() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::with(|s| {
        s.file("root/notes/locked.md", "x");
        s.dir("root/shut");
    });
    let mode = |rel: &str, mode: u32| {
        std::fs::set_permissions(
            h.s.root_path().join(rel),
            std::fs::Permissions::from_mode(mode),
        )
        .unwrap();
    };
    mode("notes/locked.md", 0o000);
    mode("shut", 0o555);
    let read = h.fails("file.read", json!({"ref": "main:notes/locked.md"}));
    let create = h.fails(
        "file.create",
        json!({"ref": "main:shut/new.md", "content": "x"}),
    );
    mode("notes/locked.md", 0o644);
    mode("shut", 0o755);
    assert_eq!(
        (read.0.as_str(), &read.1["detail"], &read.1["ref"]),
        (
            "unavailable",
            &json!("denied"),
            &json!("main:notes/locked.md")
        )
    );
    assert_eq!(
        (create.0.as_str(), &create.1["detail"], &create.1["ref"]),
        ("unavailable", &json!("denied"), &json!("main:shut/new.md"))
    );
    assert!(!h.s.root_path().join("shut/new.md").exists());
}

/// A save, a create, or a delete stopped at any of its steps answers that
/// it stopped (`spec/limits.md`, `GuestRequestMaxSecs`) and has changed
/// nothing: a schema the stop kept from being read, or a file it refers
/// to, does not make the file read-only, and a change that was made is
/// answered as made.
#[test]
fn a_change_stopped_at_any_step_answers_that_it_stopped() {
    const BOARD: &str = "root/apps/tasks/data/board.json";
    const NEW: &str = "root/apps/tasks/data/new.json";
    const OLD: &str = "{ \"version\": 1 }";
    const NEXT: &str = "{ \"version\": 1, \"title\": \"next\" }";
    let h = Harness::with(apps_with_a_schema_in_two_files);
    let shell = Principal::shell();
    let (guest, _) = open_guest(&h, "main:apps/tasks");
    let board = "main:apps/tasks/data/board.json";
    let base = revision_of(OLD);
    let changes = [
        (
            "file.write",
            &shell,
            "file.write",
            json!({"ref": board, "content": NEXT, "baseRevision": base}),
        ),
        (
            "arti_save",
            &guest,
            "tool.call",
            json!({"name": "arti_save", "arguments": {"app": "main:apps/tasks", "file": "data/board.json", "text": NEXT, "baseRevision": base}}),
        ),
        (
            "file.create",
            &shell,
            "file.create",
            json!({"ref": "main:apps/tasks/data/new.json", "content": NEXT}),
        ),
        (
            "file.delete",
            &shell,
            "file.delete",
            json!({"ref": board, "baseRevision": base}),
        ),
        (
            "arti_delete",
            &guest,
            "tool.call",
            json!({"name": "arti_delete", "arguments": {"app": "main:apps/tasks", "file": "data/board.json", "baseRevision": base}}),
        ),
    ];
    for (what, who, method, params) in &changes {
        let whole = stopped_at_each_step(what, |ctx| {
            h.s.file(BOARD, OLD);
            let _ = std::fs::remove_file(h.s.path.join(NEW));
            let answer = answered(&h, ctx, who, method, params);
            if answer.get("error").is_some() {
                assert_eq!(
                    (h.s.text(BOARD).as_deref(), h.s.exists(NEW)),
                    (Some(OLD), false),
                    "{what} answered {answer} and changed a file"
                );
            }
            answer
        });
        assert!(whole.get("result").is_some(), "{what}: {whole}");
    }
}

/// A save that its caller's grants refuse, stopped at any of its steps,
/// is never told that the app keeps the file read-only (`spec/api.md`
/// §5): only an ignored manifest or an unavailable schema does that.
#[test]
fn a_refused_save_stopped_at_any_step_does_not_blame_the_app() {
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
    let text = "{ \"version\": 1 }";
    let params = json!({"ref": "main:apps/tasks/data/board.json", "content": text, "baseRevision": revision_of(text)});
    let whole = stopped_at_each_step("a refused file.write", |ctx| {
        answered(&h, ctx, &reader, "file.write", &params)
    });
    assert_eq!(
        (
            &whole["error"]["data"]["reason"],
            &whole["error"]["data"]["detail"]
        ),
        (&json!("forbidden"), &json!("not_granted"))
    );
}

/// A change to a file an app keeps read-only, refused to a caller whose
/// grants fall short and to the app's own guest, says so when nothing
/// stops it (`spec/api.md` §5), and says that it stopped when a stop
/// keeps the app from being read (`spec/limits.md`,
/// `GuestRequestMaxSecs`): never that the grant alone is missing, which
/// sends its caller to ask for a grant that would not let it write.
#[test]
fn a_refused_change_stopped_at_any_step_is_not_told_a_grant_would_do() {
    let text = "{ \"version\": 1 }";
    /// What keeps a file read-only: its name, the scene, the app, and the
    /// file below it.
    type Scene = (&'static str, fn(&Scratch), &'static str, &'static str);
    let scenes: [Scene; 2] = [
        (
            "an ignored manifest",
            apps,
            "main:apps/readonly",
            "data/state.json",
        ),
        (
            "an unavailable schema",
            |s| {
                apps(s);
                s.file(
                    "root/apps/tasks/arti.json",
                    r#"{ "arti": 2, "schemas": { "*.json": "schemas/missing.json" } }"#,
                );
            },
            "main:apps/tasks",
            "data/board.json",
        ),
    ];
    for (scene, setup, app, below) in scenes {
        let h = Harness::with(setup);
        let file = format!("{app}/{below}");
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
        // The app's own guest is refused the same change.
        let (guest, _) = open_guest(&h, app);
        let base = revision_of(text);
        let changes = [
            (
                "file.write",
                &reader,
                "file.write",
                json!({"ref": file, "content": text, "baseRevision": base}),
            ),
            (
                "file.create",
                &reader,
                "file.create",
                json!({"ref": file, "content": text}),
            ),
            (
                "file.delete",
                &reader,
                "file.delete",
                json!({"ref": file, "baseRevision": base}),
            ),
            (
                "arti_save by the app's guest",
                &guest,
                "tool.call",
                json!({"name": "arti_save", "arguments": {"app": app, "file": below, "text": text, "baseRevision": base}}),
            ),
        ];
        for (name, who, method, params) in &changes {
            let what = format!("a refused {name} under {scene}");
            let whole = stopped_at_each_step(&what, |ctx| answered(&h, ctx, who, method, params));
            assert_eq!(
                (
                    &whole["error"]["data"]["reason"],
                    &whole["error"]["data"]["detail"]
                ),
                (&json!("forbidden"), &json!("read_only")),
                "{what}"
            );
        }
    }
}

/// Only a `cli` or `mcp` writer names its run (`spec/refs-and-storage.md`
/// §8): the shell's write keeps none, whatever its context carries.
#[test]
fn only_a_cli_or_mcp_write_names_the_run_its_context_carries() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/notes/shell.md", "hello\n");
        s.file("root/apps/tasks/data/mcp.json", "{}");
    });
    let board = "main:apps/tasks/data/board.json";
    let cli =
        h.d.mint_cli(
            &Ctx::background(),
            &crate::rpc::CliGrants {
                put: Some(board.into()),
                ..crate::rpc::CliGrants::default()
            },
        )
        .unwrap();
    let mcp =
        h.d.mint_mcp(
            &Ctx::background(),
            "a",
            &crate::rpc::McpGrants {
                apps: vec!["main:apps/tasks".into()],
                edit: vec!["main:apps/tasks".into()],
                ..crate::rpc::McpGrants::default()
            },
        )
        .unwrap();
    let writes = [
        (
            "shell",
            Principal::shell(),
            "main:notes/shell.md",
            "hello\n",
            "mine\n",
        ),
        (
            "cli",
            cli,
            board,
            "{ \"version\": 1 }",
            "{ \"version\": 1, \"n\": 1 }",
        ),
        (
            "mcp",
            mcp,
            "main:apps/tasks/data/mcp.json",
            "{}",
            "{ \"n\": 1 }",
        ),
    ];
    let mut run = Vec::new();
    for (name, who, target, was, now) in writes {
        let params = json!({"ref": target, "content": now, "baseRevision": revision_of(was)});
        let ctx = Ctx::background().running(&format!("{name}-run"));
        let written = answered(&h, &ctx, &who, "file.write", &params);
        assert!(
            written["result"]["revision"].is_string(),
            "{name}: {written}"
        );
        let listed = h.ok("history.list", json!({ "ref": target }));
        run.push(listed["entries"][0]["run"].clone());
    }
    assert_eq!(run, [Value::Null, json!("cli-run"), json!("mcp-run")]);
    let listed = h.ok("history.list", json!({"run": "cli-run"}));
    assert_eq!(listed["entries"].as_array().unwrap().len(), 1, "{listed}");
}

/// A create under a create-only folder, stopped at any step of the walk
/// that judges whether the file would be an app's entry, answers that it
/// stopped: never that the walk could not tell (`entry_unknown`), which
/// sends its caller to mend a folder that needs nothing.
#[test]
fn a_create_only_create_stopped_in_its_walk_says_it_stopped() {
    let h = Harness::with(|s| {
        s.file(
            "root/apps/x/arti.json",
            r#"{ "arti": 2, "entry": "page.html" }"#,
        );
        s.file("root/apps/x/data/inbox/.keep", "");
    });
    let agent =
        h.d.mint_mcp(
            &Ctx::background(),
            "c",
            &crate::rpc::McpGrants {
                create: vec!["main:apps/x/data/inbox".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let params = json!({"ref": "main:apps/x/data/inbox/note.md", "content": "a note\n"});
    let whole = stopped_at_each_step("a create-only create", |ctx| {
        let _ = std::fs::remove_file(h.s.path.join("root/apps/x/data/inbox/note.md"));
        answered(&h, ctx, &agent, "file.create", &params)
    });
    assert!(whole["result"]["revision"].is_string(), "{whole}");
}
