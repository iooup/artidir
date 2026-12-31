//! Minting the CLI's and an MCP client's capabilities.

use super::{CliGrants, McpGrants, MintError};
use crate::ctx::Ctx;
use crate::policy::{Makes, Op, check, check_create};
use crate::testing::{Scratch, main_ref, rpc};
use serde_json::json;

fn apps(s: &Scratch) {
    s.file("root/apps/a/app.html", "<p>");
    s.file("root/apps/a/data/x.json", "{}");
    s.file("root/apps/nested/b/app.html", "<p>");
    s.file("root/apps/broken/app.html", "<p>");
    s.file("root/apps/broken/arti.json", "{ oops");
    s.file(
        "root/apps/entry/arti.json",
        r#"{ "arti": 2, "entry": "data/index.html" }"#,
    );
    s.file("root/apps/entry/data/index.html", "<p>");
    s.file("root/notes/n.md", "x");
}

#[test]
fn the_cli_reads_what_it_names_and_puts_only_into_an_app_s_data() {
    let s = Scratch::new();
    apps(&s);
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let may = |grants: CliGrants, op: Op, r: &str| {
        let principal = d.mint_cli(&ctx, &grants).unwrap();
        let cap = d.capability_of(&principal);
        match op {
            Op::Create => check_create(&cap, &main_ref(r), Makes::Files).is_ok(),
            op => check(&cap, op, &main_ref(r)).is_ok(),
        }
    };
    let named = CliGrants {
        named: vec!["main:notes".into()],
        ..CliGrants::default()
    };
    assert!(may(named.clone(), Op::Read, "notes/n.md"));
    assert!(!may(named, Op::Write, "notes/n.md"));
    let put = |r: &str| CliGrants {
        put: Some(format!("main:{r}")),
        ..CliGrants::default()
    };
    assert!(may(
        put("apps/a/data/x.json"),
        Op::Write,
        "apps/a/data/x.json"
    ));
    assert!(may(
        put("apps/a/data/x.json"),
        Op::Read,
        "apps/a/data/x.json"
    ));
    assert!(
        !may(put("apps/a/data/x.json"), Op::Write, "apps/a/data/y.json"),
        "that one file"
    );
    assert!(may(
        put("apps/a/data/2026/09/y.md"),
        Op::Create,
        "apps/a/data/2026/09/y.md"
    ));
    let principal = d.mint_cli(&ctx, &put("apps/a/data/2026/09/y.md")).unwrap();
    let cap = d.capability_of(&principal);
    assert!(
        check_create(&cap, &main_ref("apps/a/data/2026"), Makes::Folders).is_ok(),
        "its folders"
    );
    assert!(check_create(&cap, &main_ref("apps/a/data/other"), Makes::Folders).is_err());
    assert!(
        !may(put("apps/a/app.html"), Op::Write, "apps/a/app.html"),
        "outside data/"
    );
    assert!(
        !may(
            put("apps/broken/data/s.json"),
            Op::Create,
            "apps/broken/data/s.json"
        ),
        "an ignored manifest"
    );
    assert!(
        !may(
            put("apps/entry/data/Index.html"),
            Op::Write,
            "apps/entry/data/Index.html"
        ),
        "never the entry"
    );
    assert!(
        !may(put("notes/n.md"), Op::Write, "notes/n.md"),
        "not an app's data"
    );
    assert_eq!(
        d.mint_cli(
            &ctx,
            &CliGrants {
                named: vec!["../x".into()],
                ..CliGrants::default()
            }
        )
        .err(),
        Some(MintError::InvalidRef("../x".into()))
    );
}

/// `artidir delete` deletes the one file it names, inside the `data/` of
/// the app that holds it and under the rules `put` writes by: never the
/// entry, an app whose manifest is ignored, or anything outside `data/`,
/// and never the receipts file the app's outbox names, in any spelling.
/// Its grant writes and creates nothing, and `put`'s deletes nothing.
#[test]
fn the_cli_deletes_only_the_file_it_names_inside_an_app_s_data() {
    let s = Scratch::new();
    apps(&s);
    s.file("root/apps/o/app.html", "<p>");
    s.file(
        "root/apps/o/arti.json",
        r#"{ "arti": 2, "name": "O", "outbox": { "folder": "outbox", "receipts": "receipts.json" } }"#,
    );
    s.file(
        "root/apps/o/data/receipts.json",
        r#"{ "version": 1, "receipts": [] }"#,
    );
    s.file("root/apps/o/data/outbox/a1.json", "{}");
    s.file("root/apps/p/app.html", "<p>");
    s.file(
        "root/apps/p/arti.json",
        r#"{ "arti": 2, "name": "P", "outbox": { "folder": "outbox", "receipts": "inner/data/r.json" } }"#,
    );
    s.file("root/apps/p/data/inner/app.html", "<p>");
    s.file(
        "root/apps/p/data/inner/data/r.json",
        r#"{ "version": 1, "receipts": [] }"#,
    );
    s.file("root/apps/p/data/inner/data/s.json", "{}");
    for (app, receipts) in [("q", "state/receipts.json"), ("r", "receipts.json")] {
        s.file(&format!("root/apps/{app}/app.html"), "<p>");
        s.file(
            &format!("root/apps/{app}/arti.json"),
            &format!(
                r#"{{ "arti": 2, "name": "Q", "outbox": {{ "folder": "outbox", "receipts": "{receipts}" }} }}"#
            ),
        );
    }
    s.file("root/apps/q/data/real/receipts.json", "{}");
    s.file("root/apps/q/data/real/other.json", "{}");
    s.symlink("root/apps/q/data/state", "real");
    s.file("root/apps/r/data/kept/r.json", "{}");
    s.symlink("root/apps/r/data/receipts.json", "kept/r.json");
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let may = |grants: CliGrants, op: Op, r: &str| {
        let principal = d.mint_cli(&ctx, &grants).unwrap();
        let cap = d.capability_of(&principal);
        match op {
            Op::Create => check_create(&cap, &main_ref(r), Makes::Files).is_ok(),
            op => check(&cap, op, &main_ref(r)).is_ok(),
        }
    };
    let delete = |r: &str| CliGrants {
        delete: Some(format!("main:{r}")),
        ..CliGrants::default()
    };
    let x = "apps/a/data/x.json";
    assert!(may(delete(x), Op::Delete, x));
    assert!(may(delete(x), Op::Read, x), "it reads what it names");
    assert!(!may(delete(x), Op::Write, x), "it writes nothing");
    assert!(!may(delete(x), Op::Create, "apps/a/data/y.json"));
    assert!(
        !may(delete(x), Op::Delete, "apps/a/data/y.json"),
        "that one file"
    );
    let put = CliGrants {
        put: Some(format!("main:{x}")),
        ..CliGrants::default()
    };
    assert!(!may(put, Op::Delete, x), "put deletes nothing");
    for (r, why) in [
        ("apps/a/app.html", "outside data/"),
        ("apps/a/arti.json", "the manifest"),
        ("notes/n.md", "not an app's data"),
        ("apps/broken/data/s.json", "an ignored manifest"),
        ("apps/entry/data/Index.html", "never the entry"),
        ("apps/o/data/receipts.json", "never the receipts"),
        ("apps/o/data/Receipts.json", "in no spelling"),
        (
            "apps/p/data/inner/data/r.json",
            "nor the receipts of an app around the one that holds it",
        ),
        (
            "apps/q/data/real/receipts.json",
            "nor the receipts where a folder link takes them",
        ),
        (
            "apps/r/data/kept/r.json",
            "nor where a file link takes them",
        ),
    ] {
        assert!(!may(delete(r), Op::Delete, r), "{why}");
    }
    for r in [
        "apps/o/data/outbox/a1.json",
        "apps/p/data/inner/data/s.json",
        "apps/q/data/real/other.json",
    ] {
        assert!(may(delete(r), Op::Delete, r), "the rest of data/: {r}");
    }
}

#[test]
fn mcp_grants_cover_the_apps_at_or_under_a_ref() {
    let s = Scratch::new();
    apps(&s);
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let grants = McpGrants {
        edit: vec!["main:apps".into()],
        ..McpGrants::default()
    };
    let agent = d.mint_mcp(&ctx, "c", &grants).unwrap();
    let cap = d.capability_of(&agent);
    assert!(check(&cap, Op::Write, &main_ref("apps/a/data/x.json")).is_ok());
    assert!(
        check(&cap, Op::Write, &main_ref("apps/nested/b/data/y.json")).is_ok(),
        "nested below the Ref"
    );
    assert!(
        check(&cap, Op::Read, &main_ref("apps/nested/b/app.html")).is_ok(),
        "the whole folder reads"
    );
    assert!(
        check(&cap, Op::Write, &main_ref("apps/broken/data/s.json")).is_err(),
        "an ignored manifest"
    );
    assert!(check(&cap, Op::Write, &main_ref("apps/a/app.html")).is_err());
    assert!(
        check(&cap, Op::Read, &main_ref("notes/n.md")).is_err(),
        "nothing else"
    );
    let everywhere = d
        .mint_mcp(
            &ctx,
            "e",
            &McpGrants {
                edit_everywhere: true,
                ..McpGrants::default()
            },
        )
        .unwrap();
    assert!(
        check(
            &d.capability_of(&everywhere),
            Op::Write,
            &main_ref("apps/a/data/x.json")
        )
        .is_ok()
    );
}

#[test]
fn an_agent_that_may_create_apps_makes_the_apps_folder_when_it_is_absent() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "c",
            &McpGrants {
                create_apps: true,
                ..McpGrants::default()
            },
        )
        .unwrap();
    assert!(!s.exists("root/apps"));
    let created = rpc(
        &d,
        &agent,
        "app.create",
        json!({"name": "First", "files": [{"file": "app.html", "text": "<p>"}]}),
    );
    assert_eq!(created["result"]["ref"], "main:apps/first", "{created}");
    assert_eq!(
        s.names("root/apps"),
        ["first"],
        "the folder made, and nothing staged left in it"
    );
}

#[test]
fn creating_apps_makes_folders_that_join_the_grants_and_never_a_loose_file() {
    let s = Scratch::new();
    apps(&s);
    let d = s.dispatcher();
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "c",
            &McpGrants {
                create_apps: true,
                ..McpGrants::default()
            },
        )
        .unwrap();
    let loose = rpc(
        &d,
        &agent,
        "file.create",
        json!({"ref": "main:apps/loose.html", "content": "x"}),
    );
    assert_eq!(loose["error"]["data"]["reason"], "forbidden");
    assert!(!s.exists("root/apps/loose.html"));
    let created = rpc(
        &d,
        &agent,
        "app.create",
        json!({"name": "Mine", "files": [{"file": "app.html", "text": "<p>"}, {"file": "data/a.json", "text": "[]"}]}),
    );
    assert_eq!(created["result"]["ref"], "main:apps/mine");
    let saved = rpc(
        &d,
        &agent,
        "tool.call",
        json!({"name": "arti_save", "arguments": {"app": "main:apps/mine", "file": "data/a.json", "data": [1], "baseRevision": crate::store::Revision::of(b"[]").to_string()}}),
    );
    assert!(saved.get("result").is_some(), "{saved}");
    let updated = rpc(
        &d,
        &agent,
        "tool.call",
        json!({"name": "arti_update_app", "arguments": {"app": "main:apps/mine", "text": "<p>v2", "baseRevision": crate::store::Revision::of(b"<p>").to_string()}}),
    );
    assert!(updated.get("result").is_some(), "{updated}");
    let other = rpc(
        &d,
        &agent,
        "file.read",
        json!({"ref": "main:apps/a/app.html"}),
    );
    assert_eq!(
        other["error"]["data"]["reason"], "forbidden",
        "only its own new app joins"
    );
    s.file("root/apps/readme.md", "x");
    let loose = rpc(
        &d,
        &agent,
        "file.read",
        json!({"ref": "main:apps/readme.md"}),
    );
    assert_eq!(
        loose["error"]["data"]["reason"], "forbidden",
        "creating apps reads nothing"
    );
    let listed = rpc(&d, &agent, "catalog.list", json!({"ref": "main:apps"}));
    assert_eq!(listed["error"]["data"]["reason"], "forbidden");
}

#[test]
fn a_create_only_folder_takes_files_but_never_a_manifest_an_entry_or_a_folder() {
    let s = Scratch::new();
    s.dir("root/inbox");
    let d = s.dispatcher();
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "c",
            &McpGrants {
                create: vec!["main:inbox".into()],
                ..McpGrants::default()
            },
        )
        .unwrap();
    let create = |r: &str| rpc(&d, &agent, "file.create", json!({"ref": r, "content": "x"}));
    assert!(create("main:inbox/note.md").get("result").is_some());
    for refused in [
        "main:inbox/Arti.JSON",
        "main:inbox/APP.html",
        "main:inbox/sub/x.md",
    ] {
        assert_eq!(
            create(refused)["error"]["data"]["reason"],
            "forbidden",
            "{refused}"
        );
    }
    let saved = rpc(
        &d,
        &agent,
        "tool.call",
        json!({"name": "arti_save", "arguments": {"ref": "main:inbox/note.md", "text": "y", "baseRevision": crate::store::Revision::of(b"x").to_string()}}),
    );
    assert_eq!(
        saved["error"]["data"]["reason"], "forbidden",
        "create-only: never a replace"
    );
}

#[test]
fn visible_apps_are_those_at_or_under_each_app_ref_once_and_sorted() {
    let s = Scratch::new();
    apps(&s);
    let d = s.dispatcher();
    let visible = |apps: &[&str]| {
        d.visible_apps(
            &Ctx::background(),
            &McpGrants {
                apps: apps.iter().map(|a| (*a).to_owned()).collect(),
                ..McpGrants::default()
            },
        )
    };
    assert_eq!(
        visible(&["main:apps/nested/b", "main:apps"]),
        [
            "main:apps/nested/b",
            "main:apps/a",
            "main:apps/broken",
            "main:apps/entry"
        ]
    );
    assert!(visible(&["main:notes", "../x", "gone:apps"]).is_empty());
}

/// A create-only folder never takes a file that a manifest at or above it
/// names as its entry, in any spelling a filesystem may treat as the same
/// and wherever a link takes the entry among those folders: that create
/// would make the app's page.
#[test]
fn a_create_only_folder_never_takes_a_file_a_manifest_names_as_its_entry() {
    let s = Scratch::new();
    s.file(
        "root/apps/x/arti.json",
        r#"{ "arti": 2, "entry": "data/pages/index.html" }"#,
    );
    s.dir("root/apps/x/data/pages");
    s.file(
        "root/apps/y/arti.json",
        r#"{ "arti": 2, "entry": "data/main.html" }"#,
    );
    s.dir("root/apps/y/data");
    s.file(
        "root/apps/z/arti.json",
        r#"{ "arti": 2, "entry": "data/web/index.html" }"#,
    );
    s.dir("root/apps/z/data/pages");
    std::os::unix::fs::symlink("pages", s.path.join("root/apps/z/data/web")).unwrap();
    let d = s.dispatcher();
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "c",
            &McpGrants {
                create: vec![
                    "main:apps/x/data/pages".into(),
                    "main:apps/y/data".into(),
                    "main:apps/z/data/pages".into(),
                ],
                ..McpGrants::default()
            },
        )
        .unwrap();
    let create = |r: &str| rpc(&d, &agent, "file.create", json!({"ref": r, "content": "x"}));
    for refused in [
        "main:apps/x/data/pages/index.html",
        "main:apps/x/data/pages/INDEX.html",
        "main:apps/y/data/main.html",
        "main:apps/y/data/Main.HTML",
        "main:apps/z/data/pages/index.html",
    ] {
        assert_eq!(
            create(refused)["error"]["data"]["reason"],
            "forbidden",
            "{refused}"
        );
    }
    for made in [
        "main:apps/x/data/pages/note.md",
        "main:apps/y/data/other.html",
        "main:apps/z/data/pages/note.md",
    ] {
        assert!(create(made).get("result").is_some(), "{made}");
    }
}

/// A link at an entry's own name that reaches nothing could reach the
/// file a create-only folder would take: such a create is refused, for a
/// manifest's entry and for `app.html` where no manifest is.
#[test]
fn a_create_only_folder_never_takes_a_file_an_entry_link_could_reach() {
    let s = Scratch::new();
    s.file(
        "root/apps/x/arti.json",
        r#"{ "arti": 2, "entry": "page.html" }"#,
    );
    s.dir("root/apps/x/inbox");
    std::os::unix::fs::symlink("inbox/index.html", s.path.join("root/apps/x/page.html")).unwrap();
    s.dir("root/apps/y/inbox");
    std::os::unix::fs::symlink("inbox/index.html", s.path.join("root/apps/y/app.html")).unwrap();
    let d = s.dispatcher();
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "c",
            &McpGrants {
                create: vec!["main:apps/x/inbox".into(), "main:apps/y/inbox".into()],
                ..McpGrants::default()
            },
        )
        .unwrap();
    let create = |r: &str| rpc(&d, &agent, "file.create", json!({"ref": r, "content": "x"}));
    for refused in [
        "main:apps/x/inbox/index.html",
        "main:apps/y/inbox/index.html",
    ] {
        let answer = create(refused);
        assert_eq!(answer["error"]["data"]["reason"], "forbidden", "{answer}");
        assert_eq!(
            answer["error"]["data"]["detail"], "entry_unknown",
            "{refused}: {answer}"
        );
    }
}

/// A folder above that cannot be read now could name the file as its
/// entry: a create-only folder takes nothing below it, and the refusal
/// says that the walk could not tell. A file a manifest names as its
/// entry is refused as one the grant does not cover. The folder answers
/// as one the user may not read, and its manifest's permissions are
/// taken away where that refuses this process (root passes them).
#[test]
fn a_create_only_folder_takes_no_file_below_a_folder_that_cannot_be_read() {
    for unread in ["answered", "permissions"] {
        create_below_a_folder_that_cannot_be_read(unread);
    }
}

fn create_below_a_folder_that_cannot_be_read(unread: &str) {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    if unread == "permissions"
        && !crate::testing::permissions_refuse(&s, "a create below a manifest that cannot be read")
    {
        return;
    }
    s.file("root/apps/q/arti.json", r#"{ "arti": 2 }"#);
    s.dir("root/apps/q/inbox");
    s.file(
        "root/apps/e/arti.json",
        r#"{ "arti": 2, "entry": "inbox/index.html" }"#,
    );
    s.dir("root/apps/e/inbox");
    let d = s.dispatcher();
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "c",
            &McpGrants {
                create: vec!["main:apps/q/inbox".into(), "main:apps/e/inbox".into()],
                ..McpGrants::default()
            },
        )
        .unwrap();
    let create = |r: &str| rpc(&d, &agent, "file.create", json!({"ref": r, "content": "x"}));
    let manifest = s.path.join("root/apps/q/arti.json");
    if unread == "permissions" {
        std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o000)).unwrap();
    } else {
        crate::catalog::answer_forbidden(crate::testing::rel("apps/q"));
    }
    let refused = create("main:apps/q/inbox/note.md");
    std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o644)).unwrap();
    crate::catalog::answer_as_the_disk();
    assert_eq!(
        refused["error"]["data"]["detail"], "entry_unknown",
        "{unread}: {refused}"
    );
    let entry = create("main:apps/e/inbox/index.html");
    assert_eq!(entry["error"]["data"]["detail"], "not_granted", "{entry}");
    assert!(create("main:apps/q/inbox/note.md")["result"]["revision"].is_string());
}

/// A manifest that is there and not valid names no entry the walk can
/// read, so a create-only folder in or below its folder takes no file,
/// and the refusal says that the walk could not tell; a file a manifest
/// names as its entry is refused as one the grant does not cover.
#[test]
fn a_create_only_folder_takes_no_file_below_a_manifest_that_is_not_valid() {
    let s = Scratch::new();
    s.file("root/apps/z/arti.json", "{ not a manifest");
    s.dir("root/apps/z/inbox");
    s.file(
        "root/apps/x/arti.json",
        r#"{ "arti": 2, "entry": "data/inbox/index.html" }"#,
    );
    s.dir("root/apps/x/data/inbox");
    let d = s.dispatcher();
    let agent = d
        .mint_mcp(
            &Ctx::background(),
            "c",
            &McpGrants {
                create: vec!["main:apps/z/inbox".into(), "main:apps/x/data/inbox".into()],
                ..McpGrants::default()
            },
        )
        .unwrap();
    let create = |r: &str| rpc(&d, &agent, "file.create", json!({"ref": r, "content": "x"}));
    for refused in ["main:apps/z/inbox/index.html", "main:apps/z/inbox/note.md"] {
        let answer = create(refused);
        assert_eq!(answer["error"]["data"]["reason"], "forbidden", "{answer}");
        assert_eq!(
            answer["error"]["data"]["detail"], "entry_unknown",
            "{refused}: {answer}"
        );
    }
    let entry = create("main:apps/x/data/inbox/index.html");
    assert_eq!(entry["error"]["data"]["detail"], "not_granted", "{entry}");
    let note = create("main:apps/x/data/inbox/note.md");
    assert!(note["result"]["revision"].is_string(), "{note}");
}

/// An outer app with an app in its code, one in its `data/`, a plain
/// folder in each, and an app beside it.
fn nested(s: &Scratch) {
    s.file("root/apps/site/app.html", "<p>");
    s.file("root/apps/site/style.css", "p {}");
    s.file("root/apps/site/data/x.json", "{}");
    s.file("root/apps/site/blog/app.html", "<p>");
    s.file("root/apps/site/blog/data/y.json", "{}");
    s.file("root/apps/site/data/notes/app.html", "<p>");
    s.file("root/apps/site/data/notes/data/z.json", "{}");
    s.file("root/apps/site/plain/p.md", "x");
    s.file("root/apps/site/data/plain/q.md", "x");
    s.file("root/apps/other/app.html", "<p>");
    s.file("root/apps/other/data/o.json", "{}");
}

/// Every file of [`nested`], and a new one in each of its folders.
fn every_file(s: &Scratch) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for rel in crate::testing::tree(&s.root_path()).into_keys() {
        let path = s.root_path().join(&rel);
        if path.is_dir() {
            files.push(format!("{rel}/new.txt"));
        } else {
            files.push(rel);
        }
    }
    files.sort();
    files
}

/// No grant reaches into a place a set proposes (`spec/mcp.md` §2), for
/// every place in [`nested`], every kind it proposes, and every wider or
/// narrower entry that gives a write: a file at or under the place is
/// written directly only through a grant rooted at or under the place,
/// and never both written and proposed.
#[test]
fn no_grant_reaches_into_a_place_the_set_proposes() {
    use crate::policy::{Place, check_propose, covering, folded_within};
    let s = Scratch::new();
    nested(&s);
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let files = every_file(&s);
    let places = [
        "apps",
        "apps/site",
        "apps/site/blog",
        "apps/site/data",
        "apps/site/data/notes",
        "apps/site/plain",
        "apps/site/data/plain",
    ];
    let given: [&[&str]; 3] = [
        &[],
        &["main:apps"],
        &["main:apps/site/blog", "main:apps/site/data/notes"],
    ];
    let mut checked = 0;
    for place in places {
        for (propose_edit, propose_code) in [(true, false), (false, true), (true, true)] {
            for edit in given {
                for code in given {
                    for edit_everywhere in [false, true] {
                        let at = format!("main:{place}");
                        let grants = McpGrants {
                            agent: Some("scout".into()),
                            edit: edit.iter().map(|r| (*r).to_owned()).collect(),
                            code: code.iter().map(|r| (*r).to_owned()).collect(),
                            edit_everywhere,
                            propose_edit: if propose_edit {
                                vec![at.clone()]
                            } else {
                                vec![]
                            },
                            propose_code: if propose_code {
                                vec![at.clone()]
                            } else {
                                vec![]
                            },
                            ..McpGrants::default()
                        };
                        let who = d.mint_mcp(&ctx, "c", &grants).unwrap();
                        let cap = d.capability_of(&who);
                        let place = Place {
                            written: main_ref(place),
                            resolved: None,
                        };
                        for file in &files {
                            let target = main_ref(file);
                            for op in [Op::Write, Op::Create, Op::Delete] {
                                let made = (op == Op::Create).then_some(Makes::Files);
                                let direct = match op {
                                    Op::Create => check_create(&cap, &target, Makes::Files).is_ok(),
                                    op => check(&cap, op, &target).is_ok(),
                                };
                                let proposed = check_propose(&cap, op, &target, made).is_ok();
                                let case = format!("{grants:?} {op:?} {file}");
                                assert!(!(direct && proposed), "written and proposed: {case}");
                                if direct && place.holds(&target) {
                                    for grant in covering(&cap, op, &target) {
                                        let root = crate::refs::Ref::new(
                                            grant.source.clone(),
                                            grant.root.clone(),
                                        );
                                        assert!(
                                            folded_within(&root, &place.written),
                                            "a grant at {root} reaches into the place: {case}"
                                        );
                                    }
                                }
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 10_000, "{checked}");
}

/// Inside a place, the kind its entry does not name is still given by a
/// wider entry, and the kind it names is proposed, wherever the app sits.
#[test]
fn inside_a_place_the_kind_it_does_not_name_comes_from_the_wider_entry() {
    use crate::policy::check_propose;
    let s = Scratch::new();
    nested(&s);
    let d = s.dispatcher();
    let ctx = Ctx::background();
    let mint = |edit: &[&str], code: &[&str], propose_edit: &[&str], propose_code: &[&str]| {
        let owned = |list: &[&str]| list.iter().map(|r| (*r).to_owned()).collect();
        let grants = McpGrants {
            agent: Some("scout".into()),
            edit: owned(edit),
            code: owned(code),
            propose_edit: owned(propose_edit),
            propose_code: owned(propose_code),
            ..McpGrants::default()
        };
        d.capability_of(&d.mint_mcp(&ctx, "c", &grants).unwrap())
    };
    let writes = |cap: &crate::policy::Capability, file: &str| {
        check(cap, Op::Write, &main_ref(file)).is_ok()
    };
    let proposes = |cap: &crate::policy::Capability, file: &str| {
        check_propose(cap, Op::Write, &main_ref(file), None).is_ok()
    };
    // The code of an app nested in another's code, under a wider `true`.
    let cap = mint(&[], &["main:apps"], &[], &["main:apps/site/blog"]);
    assert!(proposes(&cap, "apps/site/blog/app.html"));
    assert!(
        writes(&cap, "apps/site/style.css"),
        "the outer app's own code"
    );
    // An app in another's `data/`, under a wider `true`.
    let cap = mint(&["main:apps"], &[], &["main:apps/site/data/notes"], &[]);
    assert!(proposes(&cap, "apps/site/data/notes/data/z.json"));
    assert!(
        !writes(&cap, "apps/site/data/notes/app.html"),
        "nothing proposes it, and the place is whole"
    );
    assert!(
        writes(&cap, "apps/site/data/x.json"),
        "the outer app's own data"
    );
    // Code over an app whose edits are proposed: its code is still written.
    let cap = mint(&[], &["main:apps"], &["main:apps/site/blog"], &[]);
    assert!(proposes(&cap, "apps/site/blog/data/y.json"));
    assert!(writes(&cap, "apps/site/blog/app.html"));
    // One place over an app and the app in its code: their data waits,
    // their code is written.
    let cap = mint(&[], &["main:apps"], &["main:apps/site"], &[]);
    assert!(proposes(&cap, "apps/site/blog/data/y.json"));
    assert!(proposes(&cap, "apps/site/data/x.json"));
    assert!(writes(&cap, "apps/site/blog/app.html"));
    assert!(writes(&cap, "apps/site/style.css"));
    // An app in data the set proposes is that data: its code waits too.
    assert!(proposes(&cap, "apps/site/data/notes/app.html"));
    assert!(!writes(&cap, "apps/site/data/notes/app.html"));
}

/// A place is left out by its name, not by whether a folder there is an
/// app: one whose manifest stops naming an entry it holds is still kept
/// from a wider grant at the next mint, and so is one named with braces.
#[test]
fn a_place_is_kept_whole_by_its_name_whatever_its_folder_is_now() {
    let s = Scratch::new();
    nested(&s);
    s.file("root/apps/site/b{1}/app.html", "<p>");
    let d = s.dispatcher();
    let ctx = Ctx::background();
    for place in ["apps/site/blog", "apps/site/b{1}"] {
        let grants = McpGrants {
            agent: Some("scout".into()),
            code: vec!["main:apps".into()],
            propose_code: vec![format!("main:{place}")],
            ..McpGrants::default()
        };
        let cap = d.capability_of(&d.mint_mcp(&ctx, "c", &grants).unwrap());
        assert!(
            check(&cap, Op::Write, &main_ref(&format!("{place}/app.html"))).is_err(),
            "{place}"
        );
    }
    s.file(
        "root/apps/site/blog/arti.json",
        r#"{ "arti": 2, "entry": "missing.html" }"#,
    );
    let grants = McpGrants {
        agent: Some("scout".into()),
        code: vec!["main:apps".into()],
        propose_code: vec!["main:apps/site/blog".into()],
        ..McpGrants::default()
    };
    let cap = d.capability_of(&d.mint_mcp(&ctx, "c", &grants).unwrap());
    for file in [
        "apps/site/blog/app.html",
        "apps/site/blog/arti.json",
        "apps/site/blog/missing.html",
    ] {
        assert!(check(&cap, Op::Write, &main_ref(file)).is_err(), "{file}");
        assert!(
            check_create(&cap, &main_ref(file), Makes::Files).is_err(),
            "{file}"
        );
    }
}
