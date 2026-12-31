//! What an app writes in a folder the user bound to it with a yes to
//! writing (`spec/capabilities.md` §4): as a page does it, what no write
//! through a binding reaches, when the yes ends, and one app's writes put
//! back together.

use super::*;
use crate::clock::fake::FakeClock;
use std::time::Duration;

const TIDY: &str = "main:apps/tidy";
const ASKS: &str = r#"{ "arti": 2, "folders": { "notes": { "desc": "Notes to tag", "write": true } },
    "outbox": { "folder": "outbox" }, "databases": { "own": { "file": "own.db" } } }"#;
const READS: &str = r#"{ "arti": 2, "folders": { "notes": { "desc": "Notes to tag" } } }"#;
const SECRET: &str = "00000000000000000000000000000000000000000000000000000000000000a1";

/// An app that asks to write in one folder; notes of the user's; another
/// app with a schema and every file it asks or answers by; an agent's
/// folder; a page a manifest names; and a folder whose manifest is broken.
fn desk() -> (Harness, Arc<FakeClock>) {
    let s = Scratch::new();
    for (at, text) in [
        ("apps/tidy/app.html", "<p>"),
        ("apps/tidy/arti.json", ASKS),
        ("apps/tidy/data/mine.json", "{}"),
        ("apps/tidy/data/own.db", "db"),
        ("apps/tidy/lib.js", "code"),
        ("notes/a.md", "a0"),
        ("notes/b.md", "b0"),
        ("notes/AGENTS.md", "rules"),
        ("notes/deep/c.md", "c0"),
        ("notes/t.db", "SQLite format 3\0 and pages"),
        ("top.md", "t0"),
        ("CLAUDE.md", "rules"),
        ("apps/other/app.html", "<p>"),
        (
            "apps/other/arti.json",
            r#"{ "arti": 2, "schemas": { "n.json": "schemas/n.json" },
                 "outbox": { "folder": "outbox", "receipts": "receipts.json" },
                 "waiting": { "file": "waiting.json" }, "inbox": { "folder": "in" },
                 "databases": { "readings": { "file": "readings.db" } } }"#,
        ),
        ("apps/other/schemas/n.json", r#"{ "type": "object" }"#),
        ("apps/other/code.md", "code"),
        ("apps/other/data/n.json", "{}"),
        ("apps/other/data/free.md", "f0"),
        (
            "apps/other/data/outbox/r-1.json",
            r#"{"version":1,"id":"r-1","at":"2026-01-01T00:00:00Z","kind":"go"}"#,
        ),
        (
            "apps/other/data/receipts.json",
            r#"{"version":1,"items":[]}"#,
        ),
        (
            "apps/other/data/waiting.json",
            r#"{"version":1,"items":[]}"#,
        ),
        ("apps/other/data/in/one.txt", "one"),
        ("apps/other/data/readings.db", "db"),
        ("apps/other/data/readings.db-wal", "log"),
        (
            "agents/bank/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:apps/other/data"] } }"#,
        ),
        ("agents/bank/prompt.md", "prompt"),
        ("agents/bank/data/seen.md", "seen"),
        (
            "site/arti.json",
            r#"{ "arti": 2, "entry": "data/index.html" }"#,
        ),
        ("site/data/index.html", "<p>"),
        ("broken/arti.json", "not json"),
        ("broken/x.md", "x0"),
    ] {
        s.file(&format!("root/{at}"), text);
    }
    s.symlink("root/notes/link.md", "../apps/other/code.md");
    let clock = Arc::new(FakeClock::at_day(DAY));
    let d = Dispatcher::with_clock(Harness::config(&s), clock.clone()).unwrap();
    (Harness { s, d }, clock)
}

fn bind(h: &Harness, folder: &str, write: Option<bool>) -> Value {
    let mut params = json!({"ref": TIDY, "name": "notes", "folder": folder});
    if let Some(write) = write {
        params["write"] = write.into();
    }
    h.ok("consent.bind", params)["contract"]["folders"][0].clone()
}

type Answer = Result<Value, (String, Value)>;

/// A save as a page's own is: over `base`, or as a new file.
fn save(h: &Harness, who: &Principal, file: &str, text: &str, base: Option<&str>) -> Answer {
    tool(
        h,
        who,
        "arti_save",
        json!({"app": TIDY, "folder": "notes", "file": file, "text": text,
               "baseRevision": base.map(revision_of)}),
    )
}

fn delete(h: &Harness, who: &Principal, file: &str, base: &str) -> Answer {
    tool(
        h,
        who,
        "arti_delete",
        json!({"app": TIDY, "folder": "notes", "file": file, "baseRevision": revision_of(base)}),
    )
}

/// Why a call was refused, which never says where the folder is.
fn why(answer: Answer) -> (String, String) {
    let (reason, data) = answer.unwrap_err();
    assert!(!data.to_string().contains("main:"), "it says where: {data}");
    assert_eq!(data["folder"], "notes", "{data}");
    let detail = data["detail"].as_str().unwrap_or_default().to_owned();
    (reason, detail)
}

fn forbidden() -> (String, String) {
    ("forbidden".into(), "not_granted".into())
}

/// The app edits a note, makes one beside it and one in a folder that is
/// there, and removes one, each under the revision it read; and only once
/// the user said yes to writing, not to reading.
#[test]
fn an_app_edits_makes_and_removes_files_where_the_user_let_it_write() {
    let (h, _) = desk();
    let state = bind(&h, "main:notes", None);
    assert_eq!(
        (&state["consent"], &state["write"]),
        (&json!("granted"), &json!("required"))
    );
    let (reader, _) = open_guest(&h, TIDY);
    let read = json!({"app": TIDY, "folder": "notes", "file": "a.md"});
    assert_eq!(
        tool(&h, &reader, "arti_read", read.clone()).unwrap()["content"],
        "a0"
    );
    assert_eq!(why(save(&h, &reader, "a.md", "x", Some("a0"))), forbidden());
    assert_eq!(why(save(&h, &reader, "new.md", "x", None)), forbidden());
    assert_eq!(why(delete(&h, &reader, "a.md", "a0")), forbidden());
    let folders = |h: &Harness| h.ok("app.state", json!({"ref": TIDY}))["folders"].clone();
    assert_eq!(folders(&h), json!([{"name": "notes", "granted": true}]));

    let state = bind(&h, "main:notes", Some(true));
    assert_eq!(state["write"], "granted");
    assert_eq!(
        folders(&h),
        json!([{"name": "notes", "granted": true, "writable": true}])
    );
    let (page, _) = open_guest(&h, TIDY);
    assert_eq!(
        save(&h, &page, "a.md", "a1", Some("a0")).unwrap(),
        json!({"folder": "notes", "file": "a.md", "revision": revision_of("a1")})
    );
    save(&h, &page, "new.md", "n0", None).unwrap();
    save(&h, &page, "deep/new.md", "n1", None).unwrap();
    assert_eq!(
        delete(&h, &page, "b.md", "b0").unwrap(),
        json!({"folder": "notes", "file": "b.md"})
    );
    assert_eq!(h.s.text("root/notes/a.md"), Some("a1".into()));
    assert_eq!(h.s.text("root/notes/new.md"), Some("n0".into()));
    assert_eq!(h.s.text("root/notes/deep/new.md"), Some("n1".into()));
    assert!(!h.s.exists("root/notes/b.md"));

    // What someone else wrote meanwhile stays, and no folder is made.
    assert_eq!(why(save(&h, &page, "a.md", "x", Some("a0"))).0, "conflict");
    assert_eq!(why(delete(&h, &page, "a.md", "a0")).0, "conflict");
    assert_eq!(why(save(&h, &page, "a.md", "x", None)).0, "exists");
    let _ = why(save(&h, &page, "made/x.md", "x", None));
    assert!(!h.s.exists("root/notes/made"));
    assert_eq!(h.s.text("root/notes/a.md"), Some("a1".into()));
}

/// A yes to writing in the folder that holds every other app reaches their
/// data and nothing they run, ask, or answer by, nor what an agent takes
/// as its instructions.
#[test]
fn a_write_through_a_binding_reaches_no_code_no_instructions_and_no_request() {
    let (h, _) = desk();
    bind(&h, "main:.", Some(true));
    let (page, _) = open_guest(&h, TIDY);
    let now = |file: &str| h.s.text(&format!("root/{file}"));
    for (file, detail) in [
        // Another app's page, manifest, schema, and any file by them.
        ("apps/other/app.html", "not_granted"),
        ("apps/other/arti.json", "not_granted"),
        ("apps/other/schemas/n.json", "not_granted"),
        ("apps/other/code.md", "not_granted"),
        ("notes/link.md", "not_granted"),
        // What it asks its agents, what answers it, and what it is sent.
        ("apps/other/data/outbox/r-1.json", "not_granted"),
        ("apps/other/data/receipts.json", "not_granted"),
        ("apps/other/data/waiting.json", "not_granted"),
        ("apps/other/data/in/one.txt", "not_granted"),
        // The database another program fills.
        ("apps/other/data/readings.db", "not_granted"),
        ("apps/other/data/readings.db-wal", "not_granted"),
        ("notes/t.db", "not_granted"),
        // An agent's folder, whole, and what coding agents read by name.
        ("agents/bank/arti.json", "not_granted"),
        ("agents/bank/prompt.md", "not_granted"),
        ("agents/bank/data/seen.md", "not_granted"),
        ("CLAUDE.md", "not_granted"),
        ("notes/AGENTS.md", "not_granted"),
        // A page a manifest names, wherever it lies, and what cannot be told.
        ("site/data/index.html", "not_granted"),
        ("broken/arti.json", "not_granted"),
        ("broken/x.md", "entry_unknown"),
        // The app's own code, and its own database.
        ("apps/tidy/app.html", "not_granted"),
        ("apps/tidy/arti.json", "not_granted"),
        ("apps/tidy/lib.js", "not_granted"),
        ("apps/tidy/data/own.db", "not_granted"),
    ] {
        let was = now(file).unwrap_or_else(|| panic!("{file} is there"));
        let expected = ("forbidden".to_owned(), detail.to_owned());
        let replaced = why(save(&h, &page, file, &format!("{was}\n"), Some(&was)));
        assert_eq!(replaced, expected, "replace {file}");
        let removed = why(delete(&h, &page, file, &was));
        assert_eq!(removed, expected, "delete {file}");
        assert_eq!(now(file), Some(was), "{file}");
    }
    let asks = |id: &str| {
        format!(r#"{{"version":1,"id":"{id}","at":"2026-01-01T00:00:00Z","kind":"go"}}"#)
    };
    for (file, text) in [
        ("apps/other/data/outbox/r-2.json", asks("r-2")),
        ("apps/other/data/OUTBOX/r-3.json", asks("r-3")),
    ] {
        assert_eq!(
            why(save(&h, &page, file, &text, None)),
            forbidden(),
            "{file}"
        );
    }
    for file in [
        "apps/other/new.js",
        "apps/other/data/in/two.txt",
        "apps/other/data/readings.db-journal",
        "notes/t.db-wal",
        "notes/t.db-Journal",
        // Where a volume tells case apart, `T.DB` is no database here.
        #[cfg(target_os = "macos")]
        "notes/T.DB-Journal",
        "agents/bank/new.md",
        "agents/bank/data/new.md",
        "notes/agents.md",
        "notes/deep/GEMINI.md",
        "notes/app.html",
        "notes/Arti.JSON",
        "apps/tidy/new.js",
    ] {
        assert_eq!(
            why(save(&h, &page, file, "{}", None)),
            forbidden(),
            "create {file}"
        );
    }
    let stray = save(&h, &page, "apps/other/data/outbox/note.md", "x", None);
    assert_eq!(why(stray).0, "forbidden");
    for hidden in [".zshrc", "notes/.obsidian/app.json"] {
        let (reason, data) = save(&h, &page, hidden, "{}", None).unwrap_err();
        assert_eq!(
            (reason, data),
            ("invalid_ref".into(), json!({"reason": "invalid_ref"}))
        );
    }

    // Another app's data takes what its schema takes, and the app's own
    // follows its own rules, its requests among them.
    assert_eq!(
        why(save(&h, &page, "apps/other/data/n.json", "[]", Some("{}"))).0,
        "schema_violation"
    );
    for (file, text, base) in [
        ("apps/other/data/n.json", r#"{"n":1}"#, Some("{}")),
        ("apps/other/data/free.md", "f1", Some("f0")),
        ("apps/other/data/new.md", "n", None),
        ("top.md", "t1", Some("t0")),
        ("new.md", "n", None),
        ("apps/tidy/data/mine.json", r#"{"n":1}"#, Some("{}")),
        ("apps/tidy/data/outbox/r-1.json", &asks("r-1"), None),
    ] {
        save(&h, &page, file, text, base).unwrap_or_else(|e| panic!("{file}: {e:?}"));
        assert_eq!(now(file).as_deref(), Some(text), "{file}");
    }
    delete(&h, &page, "apps/other/data/free.md", "f1").unwrap();
}

/// A yes to writing is for one folder and lasts while the manifest asks:
/// taking it back ends it at once for a page that is open, which reads on.
#[test]
fn a_yes_to_writing_is_for_its_folder_and_ends_when_it_is_taken_back() {
    let (h, _) = desk();
    bind(&h, "main:notes", Some(true));
    let (page, _) = open_guest(&h, TIDY);
    save(&h, &page, "a.md", "a1", Some("a0")).unwrap();
    assert_eq!(bind(&h, "main:notes", Some(false))["write"], "declined");
    assert_eq!(why(save(&h, &page, "a.md", "a2", Some("a1"))), forbidden());
    assert_eq!(why(delete(&h, &page, "a.md", "a1")), forbidden());
    let read = json!({"app": TIDY, "folder": "notes", "file": "a.md"});
    tool(&h, &page, "arti_read", read.clone()).unwrap();

    // Another folder is asked for again, and so is the same one once the
    // manifest stopped asking.
    bind(&h, "main:notes", Some(true));
    assert_eq!(bind(&h, "main:apps/other/data", None)["write"], "required");
    let (page, _) = open_guest(&h, TIDY);
    assert_eq!(
        why(save(&h, &page, "free.md", "x", Some("f0"))),
        forbidden()
    );
    bind(&h, "main:notes", Some(true));
    let asked = |text: &str| {
        h.s.file("root/apps/tidy/arti.json", text);
        let contract = h.ok("artifact.inspect", json!({"ref": TIDY}))["contract"].clone();
        contract["folders"][0]["write"].clone()
    };
    assert_eq!(asked("not json"), Value::Null);
    assert_eq!(asked(ASKS), "granted", "a manifest half written ends none");
    assert_eq!(asked(READS), Value::Null);
    let (page, _) = open_guest(&h, TIDY);
    assert_eq!(why(save(&h, &page, "a.md", "x", Some("a1"))), forbidden());
    let refused = h.fails(
        "consent.bind",
        json!({"ref": TIDY, "name": "notes", "folder": "main:notes", "write": true}),
    );
    assert_eq!(refused.0, "invalid_params", "{refused:?}");
    assert_eq!(asked(ASKS), "required");
}

/// The user's yes is the desktop's alone: a page a device opened writes
/// through no binding, nor does one of the past, and each is told so.
#[test]
fn a_device_s_page_and_a_page_of_the_past_write_through_no_binding() {
    let (h, clock) = desk();
    bind(&h, "main:notes", Some(true));
    let record = json!({"version": 1, "on": true, "port": 7790, "devices": [{
        "id": "d-00000000000000a1", "name": "Test phone",
        "secret": crate::rpc::secret_digest(SECRET), "everything": true
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let settings = h.d.device_settings(&Ctx::background());
    let record = settings.authenticate(SECRET).expect("its own secret");
    let phone = h.d.mint_device(&Ctx::background(), record);
    let opened = h.as_(&phone, "guest.open", json!({"ref": TIDY})).unwrap();
    assert_eq!(opened["contract"]["folders"][0]["write"], "required");
    let page = Principal::guest(opened["instance"].as_str().unwrap());
    assert_eq!(why(save(&h, &page, "a.md", "x", Some("a0"))), forbidden());
    assert_eq!(why(delete(&h, &page, "a.md", "a0")), forbidden());
    let told = h.as_(&phone, "app.state", json!({"ref": TIDY})).unwrap();
    assert_eq!(told["folders"], json!([{"name": "notes", "granted": true}]));

    h.ok("guest.open", json!({"ref": TIDY}));
    clock.advance(Duration::from_secs(60));
    let at = crate::rpc::codec::rfc3339(crate::clock::Clock::now(clock.as_ref()));
    clock.advance(Duration::from_secs(60));
    let past = h.ok("guest.open", json!({"ref": TIDY, "at": at}));
    let past = Principal::guest(past["instance"].as_str().unwrap());
    let (reason, data) = save(&h, &past, "a.md", "x", Some("a0")).unwrap_err();
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("past"))
    );
    assert_eq!(h.s.text("root/notes/a.md"), Some("a0".into()));
}

/// History names the app that wrote outside its own folder, so what one
/// app did to others' files is listed, and put back, by itself.
#[test]
fn what_one_app_wrote_in_others_files_is_put_back_together() {
    let (h, clock) = desk();
    bind(&h, "main:.", Some(true));
    let (page, _) = open_guest(&h, TIDY);
    let since = crate::rpc::codec::rfc3339(crate::clock::Clock::now(clock.as_ref()));
    let tick = || clock.advance(Duration::from_secs(1));
    save(&h, &page, "notes/a.md", "a1", Some("a0")).unwrap();
    tick();
    save(&h, &page, "notes/a.md", "a2", Some("a1")).unwrap();
    save(&h, &page, "notes/new.md", "n", None).unwrap();
    delete(&h, &page, "apps/other/data/free.md", "f0").unwrap();
    save(&h, &page, "apps/tidy/data/mine.json", "[]", Some("{}")).unwrap();
    tick();
    h.ok(
        "file.write",
        json!({"ref": "main:top.md", "content": "t1", "baseRevision": revision_of("t0")}),
    );
    let of = |entries: &Value| -> Vec<(String, Value)> {
        let mut found: Vec<(String, Value)> = entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e["ref"].as_str().unwrap().to_owned(), e["app"].clone()))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found.dedup();
        found
    };
    let theirs = [
        "main:apps/other/data/free.md",
        "main:notes/a.md",
        "main:notes/new.md",
    ];
    assert_eq!(
        of(&h.ok("history.list", json!({"app": TIDY}))),
        theirs.map(|r| (r.to_owned(), json!(TIDY)))
    );
    let own = h.ok(
        "history.list",
        json!({"ref": "main:apps/tidy/data/mine.json"}),
    );
    assert_eq!(own["entries"][0]["app"], Value::Null, "{own}");

    let selection = json!({"app": TIDY, "since": since});
    let plan = h.ok("history.plan", selection.clone());
    let states: Vec<(&str, &str)> = plan["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["ref"].as_str().unwrap(), f["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        states,
        [
            (theirs[0], "restore"),
            (theirs[1], "restore"),
            (theirs[2], "remove")
        ]
    );
    h.ok("history.undo", selection);
    assert_eq!(h.s.text("root/notes/a.md"), Some("a0".into()));
    assert_eq!(h.s.text("root/apps/other/data/free.md"), Some("f0".into()));
    assert!(!h.s.exists("root/notes/new.md"));
    assert_eq!(h.s.text("root/apps/tidy/data/mine.json"), Some("[]".into()));
    assert_eq!(h.s.text("root/top.md"), Some("t1".into()));
    for both in [
        json!({"app": TIDY}),
        json!({"app": TIDY, "since": since, "by": "x"}),
        json!({"app": TIDY, "run": "r-1"}),
    ] {
        assert_eq!(h.fails("history.undo", both).0, "invalid_params");
    }
}
