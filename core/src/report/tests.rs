//! `check`: the textual scan of an entry, and an app's issues.

use super::{app_issues, check, code, issues_at, lint_entry};
use crate::catalog;
use crate::guest;
use crate::limits::as_usize;
use crate::manifest::Severity;
use crate::testing::{Scratch, ctx, departures, rel};
use serde_json::{Value, json};
use std::sync::Arc;

fn codes(text: &str, network: &[&str]) -> Vec<&'static str> {
    let network: Vec<String> = network.iter().map(|h| (*h).to_owned()).collect();
    lint_entry(text, &network, &[])
        .into_iter()
        .map(|i| i.code)
        .collect()
}

#[test]
fn a_self_contained_entry_is_quiet() {
    let clean = r##"<!doctype html><style>b { background: url(data:image/png;base64,AA) }</style>
<img src="data:image/png;base64,AA"><a href="#top">top</a><img src="">
<script>artidir.save("data/x.json", { n: 1 }); const x = 1;</script>"##;
    assert!(codes(clean, &[]).is_empty(), "{:?}", codes(clean, &[]));
}

/// A script names a URL only in a string: its code that names a variable
/// or a member `src` or `href` references nothing outside the entry.
#[test]
fn script_code_named_src_or_href_is_quiet() {
    for text in [
        "<script type=\"module\">const src = {};\nD.src = src;\nconst at = D.src[at.doc];</script>",
        "<script>let href = (x) => x; el.href = href; a.src=[b]; c.src = (d);</script>",
        "<SCRIPT>for (let i = 0; i<n; i++) { const src = D.src[i]; }</SCRIPT>",
        "<script>if (img.src == x) img.src = next;</script>",
        "<script>img.src = \"data:image/png;base64,AA\"; a.href = '#top'</script>",
        "<script>img.src = `data:image/png;base64,${png}`</script>",
        "<script>const src = D.src",
    ] {
        let found = codes(text, &[]);
        assert!(found.is_empty(), "{text}: {found:?}");
    }
}

#[test]
fn each_sandbox_failure_is_found_by_text() {
    let one = |text: &str| codes(text, &[]);
    for text in [
        "<script src=app.js></script>",
        "<script type=module src=app.js></script>",
        "<link href='style.css' rel=stylesheet>",
        "<a href=\"https://example.com\">x</a>",
        "<script>const src = D.src;</script><img src=bg.png>",
        "<SCRIPT>a.src = b</SCRIPT><a href=page.html>",
        "<script>img.src = \"bg.png\"</script>",
        "<script>el.href = 'x.css'</script>",
        "<script>img.src = `bg.png`</script>",
        "<style>div { background: url('bg.png') }</style>",
        "<style>@import 'x.css';</style>",
    ] {
        assert!(one(text).contains(&code::NOT_SELF_CONTAINED), "{text}");
    }
    assert_eq!(
        one("postMessage({ method: 'ui/message' })"),
        [code::TALKS_TO_MODEL]
    );
    assert_eq!(one("x = 'ui/update-model-context'"), [code::TALKS_TO_MODEL]);
    for text in [
        "indexedDB.open()",
        "document.cookie = 1",
        "caches.open('a')",
    ] {
        assert_eq!(one(text), [code::WEB_STORAGE], "{text}");
    }
    assert!(one("const caches = []; caches.push(1)").is_empty());
    // The storage layer gives a page these two (decision 55).
    for text in ["localStorage.x", "sessionStorage.setItem('a', 1)"] {
        assert!(one(text).is_empty(), "{text}");
    }
    for text in ["alert('x')", "if (confirm ('sure?'))", "prompt(\"name\")"] {
        assert_eq!(one(text), [code::MODAL_DIALOG], "{text}");
    }
    assert!(one("confirmButton()").is_empty());
    for text in [
        "window.open('x')",
        "<a target=\"_blank\">",
        "<form action=\"/x\">",
        "location = 'x'",
        "location.href='x'",
    ] {
        assert!(one(text).contains(&code::NAVIGATION), "{text}");
    }
    assert!(one("if (location == x)").is_empty());
    assert!(one("<form method=\"dialog\">").is_empty());
    assert_eq!(
        codes(
            "fetch('https://api.example.com/x'); new WebSocket('wss://live.example.com')",
            &["api.example.com"]
        ),
        [code::NETWORK_NOT_DECLARED]
    );
    assert!(codes("fetch('https://API.example.com/x')", &["api.example.com"]).is_empty());
    let all = lint_entry("alert(1); indexedDB; alert(2)", &[], &[]);
    assert_eq!(all.len(), 2, "each finding once");
    assert!(all.iter().all(|i| i.severity == Severity::Warning));
    assert_eq!(
        lint_entry("ui/message", &[], &[])[0].severity,
        Severity::Advisory
    );
}

/// The policy shows an image from a consented host, so an `<img>` of one
/// needs nothing in the page; nothing else a host serves loads.
#[test]
fn an_image_from_a_declared_host_is_quiet_and_nothing_else_of_it_is() {
    let hosts = &["img.example.com"];
    for text in [
        "<img src=\"https://img.example.com/a.png\">",
        "<IMG alt=x SRC='HTTPS://IMG.example.com?id=1'>",
        "<img src=https://img.example.com>",
        "<script>el.innerHTML = `<img src=\"https://img.example.com/${id}.png\">`</script>",
    ] {
        assert!(
            codes(text, hosts).is_empty(),
            "{text}: {:?}",
            codes(text, hosts)
        );
        assert_eq!(
            codes(text, &[]),
            [code::NOT_SELF_CONTAINED, code::NETWORK_NOT_DECLARED],
            "{text}"
        );
    }
    for text in [
        "<img src=\"http://img.example.com/a.png\">",
        "<img src=\"https://img.example.com:8443/a.png\">",
        "<img src=\"//img.example.com/a.png\">",
        "<img src=\"https://x@img.example.com/a.png\">",
        "<img src=\"https://img.example.com.other.example/a.png\">",
        "<img src=a.png>",
        "<script src=\"https://img.example.com/a.js\"></script>",
        "<script>s.src = \"https://img.example.com/a.js\"</script>",
        "<audio src=\"https://img.example.com/a.mp3\"></audio>",
        "<link rel=stylesheet href=\"https://img.example.com/a.css\">",
        "<style>@font-face { src: url(https://img.example.com/a.woff2) }</style>",
        "<img src=\"https://img.example.com/a.png\"><img src=b.png>",
    ] {
        assert!(
            codes(text, hosts).contains(&code::NOT_SELF_CONTAINED),
            "{text}"
        );
    }
}

/// The URLs `external_code` names in `text`, in order.
fn named(text: &str) -> Vec<String> {
    lint_entry(text, &[], &[])
        .into_iter()
        .filter(|i| i.code == code::EXTERNAL_CODE)
        .inspect(|i| assert_eq!(i.severity, Severity::Warning))
        .filter_map(|i| i.url)
        .collect()
}

#[test]
fn each_script_and_stylesheet_from_elsewhere_is_named_once_in_order() {
    let page = r#"<!doctype html><head>
<link rel="preconnect" href="https://fonts.gstatic.com">
<link href='https://fonts.googleapis.com/css2?family=Inter' rel="stylesheet">
<LINK REL="alternate stylesheet" HREF=theme.css>
<link rel=icon href=favicon.png>
<style>@import url("https://cdn.example/reset.css"); @import 'local.css';</style>
<script src="https://cdn.jsdelivr.net/npm/chart.js"></script>
<script type=module src=app.js></script>
<script src="data:text/javascript,1"></script><script src="blob:x"></script>
<script src="https://cdn.jsdelivr.net/npm/chart.js"></script>
<script>const s = document.createElement('script'); s.src = 'x.js';</script>"#;
    assert_eq!(
        named(page),
        [
            "https://fonts.googleapis.com/css2?family=Inter",
            "theme.css",
            "https://cdn.example/reset.css",
            "local.css",
            "https://cdn.jsdelivr.net/npm/chart.js",
            "app.js",
        ]
    );
    let codes = codes(page, &[]);
    assert!(codes.contains(&code::NOT_SELF_CONTAINED), "it stays");
    assert!(codes.contains(&code::NETWORK_NOT_DECLARED));
    assert!(named("<script>let a = 1</script><link rel=icon href=x.png>").is_empty());
    let many: String = (0..40)
        .map(|n| format!("<script src=\"https://cdn.example/{n}.js\"></script>"))
        .collect();
    let many = named(&many);
    assert_eq!(many.len(), as_usize::EXTERNAL_CODE_MAX);
    assert_eq!(many[31], "https://cdn.example/31.js");
    let long = format!(
        "<script src=\"https://cdn.example/{}é.js\"></script>",
        "a".repeat(1003)
    );
    let cut = named(&long);
    assert_eq!(
        cut[0].len(),
        as_usize::EXTERNAL_CODE_URL_MAX_BYTES - 1,
        "at a character"
    );
    assert!(cut[0].ends_with('a'));
    // The URL is page text: it is kept as the page gave it, and shown
    // escaped (`artidir check`'s line, `spec/cli.md` §2).
    assert_eq!(
        named("<script src=\"https://x.example/\u{1b}[2J\u{202e}.js\"></script>"),
        ["https://x.example/\u{1b}[2J\u{202e}.js"]
    );
}

#[test]
fn an_app_s_issues_join_its_manifest_schemas_entry_and_data() {
    let s = Scratch::new();
    s.file(
        "root/apps/w/arti.json",
        r#"{ "arti": 2, "sort": "name", "schemas": { "a.json": "schemas/a.json", "b.json": "schemas/missing.json" } }"#,
    );
    s.file("root/apps/w/schemas/a.json", r#"{ "type": "array" }"#);
    s.file(
        "root/apps/w/app.html",
        "<script>alert(1)</script><script src=a.js></script><script src=b.js></script>",
    );
    s.file("root/apps/w/data/a.json", "{}");
    s.bytes(
        "root/apps/w/data/big.bin",
        &vec![0; as_usize::MCP_READ_MAX_BYTES + 1],
    );
    let root = Arc::new(s.root());
    let folder = catalog::folder(&ctx(), &root, &rel("apps/w")).unwrap();
    let contract = guest::contract(&ctx(), &root, &folder, None, None).unwrap();
    let holds = guest::holds(&ctx(), &root, &folder).unwrap();
    let found = app_issues(&ctx(), &root, &folder, &contract, &holds).unwrap();
    let urls: Vec<_> = found.iter().filter_map(|i| i.url.as_deref()).collect();
    assert_eq!(urls, ["a.js", "b.js"], "each URL is an issue of its own");
    let issues: Vec<(&str, Option<String>)> = found.into_iter().map(|i| (i.code, i.at)).collect();
    let has = |c: &str, at: Option<&str>| {
        issues
            .iter()
            .any(|(code, a)| *code == c && a.as_deref() == at)
    };
    assert!(has("field_inert", Some("/sort")), "{issues:?}");
    assert!(
        has(code::SCHEMA_UNAVAILABLE, Some("/schemas/b.json")),
        "{issues:?}"
    );
    assert!(has(code::MODAL_DIALOG, None), "{issues:?}");
    assert!(
        has(code::DATA_SCHEMA_MISMATCH, Some("/schemas/a.json")),
        "{issues:?}"
    );
    assert!(has(code::TOO_LARGE_FOR_CHAT, None), "{issues:?}");
}

#[test]
fn check_reports_an_agent_card_s_issues() {
    let s = Scratch::new();
    s.file(
        "root/agents/monthly/arti.json",
        r#"{ "arti": 2, "agent": { "fills": ["main:apps/w/data"], "expect": "P1M" } }"#,
    );
    s.file(
        "root/agents/fine/arti.json",
        r#"{ "arti": 2, "agent": { "fills": ["main:apps/w/data"], "expect": "P1D" } }"#,
    );
    s.file(
        "root/apps/w/arti.json",
        r#"{ "arti": 2, "agent": { "fills": ["main:apps/w/data"] } }"#,
    );
    s.file("root/apps/w/app.html", "<p>w</p>");
    let root = Arc::new(s.root());
    let issues = |at: &str| -> Vec<(String, String, Option<String>)> {
        issues_at(&ctx(), &root, &rel(at))
            .unwrap()
            .into_iter()
            .map(|i| (i.code, i.severity, i.at))
            .collect()
    };
    assert_eq!(
        issues("agents/monthly"),
        [(
            "field_invalid".to_owned(),
            "error".to_owned(),
            Some("/agent/expect".to_owned())
        )]
    );
    assert_eq!(issues("agents/fine"), []);
    assert_eq!(
        issues("apps/w"),
        [(
            "field_inert".to_owned(),
            "advisory".to_owned(),
            Some("/agent".to_owned())
        )]
    );
}

/// An agent folder that holds what looks like a secret is warned of; an app
/// or a plain folder is not scanned, text that only speaks of secrets is
/// quiet, and a hidden file is never read, as the core reads no hidden
/// name.
#[test]
fn check_warns_of_credential_like_text_in_an_agent_folder() {
    let card = r#"{ "arti": 2, "agent": { "fills": ["main:apps/w/data"] } }"#;
    let s = Scratch::new();
    for (name, text) in [
        ("key", "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n"),
        ("aws", "id = AKIAABCDEFGHIJKLMNOP\n"),
        (
            "github",
            "token: ghp_abcdefghijklmnopqrstuvwxyz0123456789\n",
        ),
        ("slack", "xoxb-1234567890-abcdef\n"),
        (
            "model",
            "ANTHROPIC_API_KEY=sk-ant-abcdefghijklmnopqrstuvwxyz\n",
        ),
        ("assigned", "password = \"hunter2hunter2\"\n"),
        ("hidden", ""),
        ("nested", ""),
        (
            "quiet",
            "Never put a key, a token, or a password here.\npassword = \"<your password>\"\napi_key: \"${API_KEY}\"\n",
        ),
        ("plain", "password = \"hunter2hunter2\"\n"),
    ] {
        if name != "plain" {
            s.file(&format!("root/agents/{name}/arti.json"), card);
        }
        if !text.is_empty() {
            s.file(&format!("root/agents/{name}/run/task.txt"), text);
        }
    }
    s.file("root/agents/hidden/.env", "SECRET=\"abcdefgh12345678\"\n");
    s.file(
        "root/agents/nested/state/deep/token.txt",
        "client_secret: 'abcdefgh12345678'\n",
    );
    s.file("root/apps/w/app.html", "<p>w</p>");
    s.file("root/apps/w/notes.txt", "password = \"hunter2hunter2\"\n");
    let root = Arc::new(s.root());
    let warned = |at: &str| {
        issues_at(&ctx(), &root, &rel(at))
            .unwrap()
            .iter()
            .any(|i| i.code == code::CREDENTIAL_LIKE && i.severity == "warning" && i.at.is_none())
    };
    for name in [
        "key", "aws", "github", "slack", "model", "assigned", "nested",
    ] {
        assert!(warned(&format!("agents/{name}")), "{name}");
    }
    for name in ["quiet", "hidden", "plain"] {
        assert!(!warned(&format!("agents/{name}")), "{name}");
    }
    assert!(!warned("apps/w"), "only agent folders are scanned");
}

#[test]
fn a_folder_the_manifest_does_not_ask_for_is_warned_of_once() {
    let scan = |text: &str, folders: &[&str]| -> Vec<&'static str> {
        lint_entry(text, &[], folders)
            .into_iter()
            .map(|i| i.code)
            .collect()
    };
    let entry = r#"const labs = artidir.folder("labs"); artidir.folder( 'notes' ).list(); client.folder(`labs`)"#;
    assert!(scan(entry, &["labs", "notes"]).is_empty());
    assert_eq!(scan(entry, &["labs"]), [code::FOLDER_NOT_DECLARED]);
    assert_eq!(
        scan(entry, &[]),
        [code::FOLDER_NOT_DECLARED],
        "each finding once"
    );
    assert!(
        scan("artidir.folder(name); folders.folder(x)", &[]).is_empty(),
        "a name the scan cannot read is not guessed"
    );
    assert_eq!(
        lint_entry(r#"artidir.folder("labs")"#, &[], &[])[0].severity,
        Severity::Warning
    );
}

/// `check` judges an outbox file, the receipts file, and the waiting file
/// by their shapes (`spec/format.md` §3.5), and says where the manifest
/// names each; a file directly in the outbox folder alone is an outbox
/// file.
#[test]
fn check_warns_of_a_file_that_breaks_its_shape_at_the_member_that_names_it() {
    let s = Scratch::new();
    s.file("root/apps/desk/app.html", "<p>desk</p>");
    s.file(
        "root/apps/desk/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" },
             "waiting": { "file": "waiting.json" } }"#,
    );
    let root = Arc::new(s.root());
    let issues = || -> Vec<(String, String, Option<String>)> {
        issues_at(&ctx(), &root, &rel("apps/desk"))
            .unwrap()
            .into_iter()
            .map(|i| (i.code, i.severity, i.at))
            .collect()
    };
    assert_eq!(issues(), [], "an app whose outbox is empty is quiet");

    s.file(
        "root/apps/desk/data/outbox/m-1.json",
        r#"{ "version": 1, "id": "m-1", "at": "2026-12-19T10:15:00Z", "kind": "message" }"#,
    );
    s.file(
        "root/apps/desk/data/receipts.json",
        r#"{ "version": 1, "items": [ { "id": "m-1", "status": "done", "at": "2026-12-19T10:15:04Z" } ] }"#,
    );
    s.file(
        "root/apps/desk/data/waiting.json",
        r#"{ "version": 1, "items": [] }"#,
    );
    s.file("root/apps/desk/data/outbox/drafts/free.json", "[]");
    s.file("root/apps/desk/data/outbox/notes.md", "not an outbox file");
    assert_eq!(issues(), [], "files that have their shapes are quiet");

    let warning = |at: &str| {
        (
            code::DATA_SCHEMA_MISMATCH.to_owned(),
            "warning".to_owned(),
            Some(at.to_owned()),
        )
    };
    s.file(
        "root/apps/desk/data/outbox/m-2.json",
        r#"{ "version": 1, "id": "m-1", "at": "2026-12-19T10:15:00Z", "kind": "message" }"#,
    );
    s.file("root/apps/desk/data/outbox/m-3.json", r#"{ "id": "m-3" }"#);
    assert_eq!(
        issues(),
        [warning("/outbox/folder")],
        "each finding once, however many files break the shape"
    );
    s.file(
        "root/apps/desk/data/receipts.json",
        r#"{ "version": 1, "items": [ { "id": "m-1", "status": "sent", "at": "2026-12-19T10:15:04Z" } ] }"#,
    );
    s.file("root/apps/desk/data/waiting.json", r#"{ "version": 1 }"#);
    let mut found = issues();
    found.sort();
    assert_eq!(
        found,
        [
            warning("/outbox/folder"),
            warning("/outbox/receipts"),
            warning("/waiting/file")
        ]
    );
}

/// A shape fails nothing where it is drawn, so `check` is where its writer
/// learns that it is not drawn, or not as the file says
/// (`spec/format.md` §3.4).
#[test]
fn check_advises_of_a_shape_that_is_not_drawn_as_its_file_says() {
    let s = Scratch::new();
    s.file("root/apps/pulse/app.html", "<p>pulse</p>");
    let root = Arc::new(s.root());
    let issues = |shape: &str, data: &str| -> Vec<(String, Option<String>)> {
        s.file(
            "root/apps/pulse/arti.json",
            &format!(r#"{{ "arti": 2, "tile": {{ "file": "now.json", "shape": "{shape}" }} }}"#),
        );
        s.file("root/apps/pulse/data/now.json", data);
        let found = issues_at(&ctx(), &root, &rel("apps/pulse")).unwrap();
        assert!(found.iter().all(|i| i.severity == "advisory"));
        found.into_iter().map(|i| (i.code, i.at)).collect()
    };
    let at = |code: &str, at: &str| (code.to_owned(), Some(at.to_owned()));
    assert_eq!(issues("bars", r#"{ "values": [1, -1, null] }"#), []);
    assert_eq!(issues("bars", r#"{ "values": [] }"#), [], "nothing yet");
    assert_eq!(
        issues("rings", r#"{ "values": [45] }"#),
        [at(code::TILE_SHAPE, "/tile/values")],
        "drawn, but not as the file says"
    );
    assert_eq!(
        issues("rings", r#"{ "line": "Kept", "values": ["45%"] }"#),
        [at(code::TILE_SHAPE, "/tile/values")]
    );
    assert_eq!(
        issues("rings", "{}"),
        [
            at(code::TILE_EMPTY, "/tile"),
            at(code::TILE_SHAPE, "/tile/values")
        ]
    );
    assert_eq!(
        issues("ring", r#"{ "line": "Kept", "values": [0.5] }"#),
        [at(code::TILE_SHAPE, "/tile/shape")],
        "a name no window draws"
    );
}

/// A tile fails nothing where it is shown, so `check` is where its writer
/// learns that it shows nothing (`spec/format.md` §3.4).
#[test]
fn check_advises_of_a_tile_that_gives_neither_a_line_nor_a_count() {
    let s = Scratch::new();
    s.file("root/apps/pulse/app.html", "<p>pulse</p>");
    s.file(
        "root/apps/pulse/arti.json",
        r#"{ "arti": 2, "tile": { "file": "status.json", "count": "/open" } }"#,
    );
    s.file("root/apps/plain/app.html", "<p>plain</p>");
    s.file("root/apps/plain/arti.json", r#"{ "arti": 2 }"#);
    let root = Arc::new(s.root());
    let issues = |app: &str| -> Vec<(String, String, Option<String>)> {
        issues_at(&ctx(), &root, &rel(app))
            .unwrap()
            .into_iter()
            .map(|i| (i.code, i.severity, i.at))
            .collect()
    };
    let empty = [(
        code::TILE_EMPTY.to_owned(),
        "advisory".to_owned(),
        Some("/tile".to_owned()),
    )];
    assert_eq!(issues("apps/plain"), [], "an app without a tile is quiet");
    assert_eq!(issues("apps/pulse"), empty, "the file is missing");
    for text in [
        "{ \"line\": \"half a file",
        r#"{ "line": 7, "open": "many" }"#,
        r#"{ "count": 3 }"#,
        r#"{ "line": " " }"#,
    ] {
        s.file("root/apps/pulse/data/status.json", text);
        assert_eq!(issues("apps/pulse"), empty, "{text}");
    }
    for text in [
        r#"{ "line": "3 builds wait" }"#,
        r#"{ "open": [] }"#,
        r#"{ "line": "3 builds wait", "open": 3 }"#,
    ] {
        s.file("root/apps/pulse/data/status.json", text);
        assert_eq!(issues("apps/pulse"), [], "{text}");
    }
    // What a link out of the app folder reaches is not the app's to show.
    s.file("root/outside.json", r#"{ "line": "from outside the app" }"#);
    std::fs::remove_file(s.root_path().join("apps/pulse/data/status.json")).unwrap();
    s.symlink("root/apps/pulse/data/status.json", "../../../outside.json");
    assert_eq!(issues("apps/pulse"), empty, "a link out of the app folder");
}

/// `artidir check --json` writes what `spec/schemas/report.v1.schema.json`
/// says, for every kind of artifact and manifest it reports: a valid
/// manifest, an ignored one, none, a folder's, and an agent's card.
#[test]
fn the_report_is_what_its_schema_says() {
    let schema: Value =
        serde_json::from_str(include_str!("../../../spec/schemas/report.v1.schema.json")).unwrap();
    let s = Scratch::new();
    s.file(
        "root/apps/tasks/arti.json",
        r#"{ "arti": 2, "name": "Tasks", "network": ["api.example.com"],
             "schemas": { "data/tasks.json": "schemas/tasks.schema.json" } }"#,
    );
    s.file("root/apps/tasks/app.html", "<p>tasks</p>");
    s.file(
        "root/apps/tasks/schemas/tasks.schema.json",
        r#"{ "type": "object" }"#,
    );
    s.file("root/apps/tasks/data/tasks.json", "{}");
    s.file("root/apps/plain/app.html", "<p>plain</p>");
    s.file("root/apps/old/arti.json", r#"{ "arti": 1 }"#);
    s.file("root/apps/old/app.html", "<p>old</p>");
    s.file("root/apps/broken/arti.json", r#"{ "arti": 2, "name": 7 }"#);
    s.file("root/apps/broken/app.html", "<p>broken</p>");
    s.file("root/notes/arti.json", r#"{ "arti": 2, "name": "Notes" }"#);
    s.file(
        "root/agents/a/arti.json",
        r#"{ "arti": 2, "agent": { "fills": ["main:apps/tasks/data"] } }"#,
    );
    let report = check(&ctx(), &[("root".to_owned(), s.root_path())]).unwrap();
    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(
        departures(&schema["$defs"], &schema, &value, ""),
        Vec::<String>::new()
    );
    let artifacts = value["results"][0]["artifacts"].as_array().unwrap();
    let arti = |rel: &str| {
        artifacts
            .iter()
            .find(|a| a["rel"] == rel)
            .map(|a| a["manifest"]["arti"].clone())
    };
    assert_eq!(arti("apps/tasks"), Some(json!(2)));
    assert_eq!(arti("apps/broken"), Some(json!(2)), "read, then ignored");
    assert_eq!(arti("apps/old"), Some(Value::Null), "a version not read");

    let mut wrong = value.clone();
    let at = artifacts
        .iter()
        .position(|a| a["rel"] == "apps/tasks")
        .unwrap();
    wrong["results"][0]["artifacts"][at]["manifest"]["arti"] = json!(1);
    assert_eq!(
        departures(&schema["$defs"], &schema, &wrong, ""),
        [format!("/results/0/artifacts/{at}/manifest/arti: not 2")],
        "the core writes no other version"
    );
}
