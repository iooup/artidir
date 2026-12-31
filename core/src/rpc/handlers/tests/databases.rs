//! `arti_query` and the databases an app reads (`spec/format.md` §3.11),
//! over a stand-in for the host's `artidir-query` that keeps what it was
//! asked and answers in turn; the program itself is tested in `query/`.

use super::*;
use std::io::{Error, ErrorKind};
use std::sync::Mutex;

const DESK: &str = "main:apps/desk";
const LEDGER: &str = "main:lab/ledger.db";
/// What the core looks for in a file the user chooses.
const DATABASE: &str = "SQLite format 3\0 and pages";
const ROWS: &str = r#"{"columns":["n"],"rows":[[1.50]],"truncated":true}"#;

/// What the stand-in was asked, each request as the program would read it.
type Asked = Arc<Mutex<Vec<Value>>>;

/// An app that names one database of its own and asks for another, over a
/// stand-in that gives `answers` in turn, and then `ROWS`.
fn desk(answers: Vec<std::io::Result<&'static str>>) -> (Harness, Asked) {
    let mut h = Harness::with(|s| {
        s.file(
            "root/apps/desk/app.html",
            "<!doctype html><script>artidir.database('readings')</script>",
        );
        s.file(
            "root/apps/desk/arti.json",
            r#"{"arti": 2, "databases": {"readings": {"file": "in/readings.db"}, "ledger": {}}}"#,
        );
        s.file("root/apps/desk/data/in/readings.db", DATABASE);
        s.file("root/apps/desk/data/notes.json", "{}");
        s.file("root/lab/ledger.db", DATABASE);
        s.file("root/lab/other.db", DATABASE);
    });
    let asked = Asked::default();
    let (kept, answers) = (Arc::clone(&asked), Mutex::new(answers.into_iter()));
    h.d = h.d.with_query(move |request, within, _| {
        assert_eq!(within.as_millis(), 3_000);
        kept.lock()
            .unwrap()
            .push(serde_json::from_slice(request).unwrap());
        let next = answers.lock().unwrap().next();
        next.unwrap_or(Ok(ROWS))
            .map(|text| text.as_bytes().to_vec())
    });
    (h, asked)
}

fn query(h: &Harness, who: &Principal, database: &str) -> Result<Value, (String, Value)> {
    tool(
        h,
        who,
        "arti_query",
        json!({"app": DESK, "database": database, "sql": "select ? as n", "params": [1.5, "x", null]}),
    )
}

fn bind(h: &Harness, file: &str) {
    h.ok(
        "consent.bindDatabase",
        json!({"ref": DESK, "name": "ledger", "file": file}),
    );
}

fn why(answer: Result<Value, (String, Value)>) -> (String, Option<String>) {
    let (reason, data) = answer.unwrap_err();
    assert!(
        !data.to_string().contains("lab/"),
        "it never says where: {data}"
    );
    (reason, data["detail"].as_str().map(str::to_owned))
}

fn refused(detail: Option<&str>) -> (String, Option<String>) {
    ("forbidden".to_owned(), detail.map(str::to_owned))
}

/// The app's own database is queried with no question; another program's
/// only while the user's choice stands, and by nothing but a query.
#[test]
fn a_page_queries_its_own_database_and_another_program_s_once_the_user_chose_it() {
    let (h, asked) = desk(Vec::new());
    let (guest, _) = open_guest(&h, DESK);
    let answer = query(&h, &guest, "readings").unwrap();
    assert_eq!(
        answer,
        json!({"database": "readings", "columns": ["n"], "rows": [[1.50]], "truncated": true})
    );
    let file = h.s.root_path().canonicalize().unwrap();
    let meta = std::fs::metadata(file.join("apps/desk/data/in/readings.db")).unwrap();
    assert_eq!(
        asked.lock().unwrap().as_slice(),
        [json!({
            "path": file.join("apps/desk/data/in/readings.db"),
            "device": std::os::unix::fs::MetadataExt::dev(&meta),
            "inode": std::os::unix::fs::MetadataExt::ino(&meta),
            "sql": "select ? as n",
            "params": [1.5, "x", null],
        })]
    );
    assert_eq!(
        why(query(&h, &guest, "ledger")),
        refused(Some("not_granted"))
    );

    bind(&h, LEDGER);
    assert_eq!(
        why(query(&h, &guest, "ledger")),
        refused(Some("not_granted")),
        "a guest holds what the user chose once it opens again"
    );
    let (again, opened) = open_guest(&h, DESK);
    assert_eq!(opened["contract"]["databases"][0]["file"], LEDGER);
    assert_eq!(query(&h, &again, "ledger").unwrap()["database"], "ledger");
    for (method, params) in [
        ("file.read", json!({"ref": LEDGER})),
        ("catalog.list", json!({"ref": "main:lab"})),
        ("watch.subscribe", json!({"dir": "main:lab"})),
        ("watch.subscribe", json!({"refs": ["main:lab/other.db"]})),
    ] {
        let (reason, _) = h.as_(&again, method, params.clone()).unwrap_err();
        assert_eq!(reason, "forbidden", "{method} {params}");
    }
    h.as_(
        &again,
        "watch.subscribe",
        json!({"refs": [LEDGER, "main:lab/ledger.db-wal"]}),
    )
    .unwrap();

    bind(&h, "main:lab/other.db");
    assert_eq!(
        why(query(&h, &again, "ledger")),
        refused(Some("not_granted")),
        "changed"
    );
    let (last, _) = open_guest(&h, DESK);
    query(&h, &last, "ledger").unwrap();
    h.ok(
        "consent.unbindDatabase",
        json!({"ref": DESK, "name": "ledger"}),
    );
    assert_eq!(
        why(query(&h, &last, "ledger")),
        refused(Some("not_granted")),
        "taken back"
    );
    query(&h, &last, "readings").unwrap();
    assert_eq!(asked.lock().unwrap().len(), 4, "none of the refused ran");
}

/// A database taken back ends for every open guest, whatever the app's
/// manifest says of the request by then.
#[test]
fn a_database_taken_back_ends_whatever_the_manifest_says_now() {
    for now in [
        r#"{"arti": 2, "databases": {"readings": {"file": "in/readings.db"}}}"#,
        r#"{"arti": 2, "databases": {"ledger": {"file": "in/readings.db"}}}"#,
        "not json",
    ] {
        let (h, _) = desk(Vec::new());
        bind(&h, LEDGER);
        let (guest, _) = open_guest(&h, DESK);
        query(&h, &guest, "ledger").unwrap();
        h.s.file("root/apps/desk/arti.json", now);
        h.ok(
            "consent.unbindDatabase",
            json!({"ref": DESK, "name": "ledger"}),
        );
        assert_eq!(
            why(query(&h, &guest, "ledger")),
            refused(Some("not_granted")),
            "{now}"
        );
        query(&h, &guest, "readings").unwrap();
    }
}

/// Only a page's database is looked at between events: a file the shell
/// watches is told of as any other.
#[test]
fn a_file_is_looked_at_for_the_page_that_queries_it_alone() {
    let (h, _) = desk(Vec::new());
    let database = json!({"refs": ["main:apps/desk/data/in/readings.db"]});
    h.ok("watch.subscribe", database.clone());
    assert_eq!(h.d.watch.held(), 0);
    let (guest, _) = open_guest(&h, DESK);
    let notes = json!({"refs": ["main:apps/desk/data/notes.json"]});
    h.as_(&guest, "watch.subscribe", notes).unwrap();
    assert_eq!(h.d.watch.held(), 0);
    h.as_(&guest, "watch.subscribe", database).unwrap();
    assert_eq!(h.d.watch.held(), 1);
}

/// A query reads the file at its place, never one a link there leads to,
/// whoever put the link: the page's own folder is one other programs write.
#[test]
fn a_link_in_a_database_s_place_is_never_followed() {
    let (h, asked) = desk(Vec::new());
    bind(&h, "main:lab/other.db");
    let (guest, _) = open_guest(&h, DESK);
    for (name, at, target) in [
        (
            "readings",
            "root/apps/desk/data/in/readings.db",
            "../../../../lab/ledger.db",
        ),
        ("ledger", "root/lab/other.db", "ledger.db"),
    ] {
        std::fs::remove_file(h.s.path.join(at)).unwrap();
        assert_eq!(why(query(&h, &guest, name)).0, "not_found", "{name}");
        h.s.symlink(at, target);
        assert_eq!(
            why(query(&h, &guest, name)),
            refused(Some("link")),
            "{name}"
        );
    }
    assert!(asked.lock().unwrap().is_empty());
}

/// What the program answers is said by the request's name, and never where
/// the file is.
#[test]
fn what_keeps_a_database_from_answering_is_said_and_not_where_it_is() {
    let answers = vec![
        Ok(r#"{"error": "not_a_read", "message": null}"#),
        Ok(r#"{"error": "sql", "message": "no such column: x"}"#),
        Ok(r#"{"error": "locked", "message": null}"#),
        Err(ErrorKind::TimedOut.into()),
        Err(Error::other("in lab/ledger.db")),
        Ok("not json"),
        // Another file took its place as it was read, and once it settles
        // the statement runs.
        Ok(r#"{"error": "replaced", "message": null}"#),
        Ok(ROWS),
        Ok(r#"{"error": "replaced", "message": null}"#),
        Ok(r#"{"error": "replaced", "message": null}"#),
        Ok(r#"{"error": "replaced", "message": null}"#),
    ];
    let (h, asked) = desk(answers);
    bind(&h, LEDGER);
    let (guest, _) = open_guest(&h, DESK);
    let mut said = Vec::new();
    for _ in 0..8 {
        said.push(query(&h, &guest, "ledger").map_or_else(
            |(reason, data)| {
                // A page's author reads why, and for nothing else.
                let words = (data["detail"] == "sql").then_some("no such column: x");
                assert_eq!(data["message"].as_str(), words, "{data}");
                why(Err((reason, data)))
            },
            |answer| {
                (
                    "rows".to_owned(),
                    answer["database"].as_str().map(str::to_owned),
                )
            },
        ));
    }
    let said: Vec<(&str, Option<&str>)> = said
        .iter()
        .map(|(reason, detail)| (reason.as_str(), detail.as_deref()))
        .collect();
    assert_eq!(
        said,
        [
            ("invalid_params", Some("not_a_read")),
            ("invalid_params", Some("sql")),
            ("unavailable", Some("locked")),
            ("unavailable", Some("timed_out")),
            ("internal", None),
            ("internal", None),
            ("rows", Some("ledger")),
            ("unavailable", Some("replaced")),
        ]
    );
    assert_eq!(asked.lock().unwrap().len(), 11);
}

/// The page's own database is a program's to fill: it is no data file of
/// the app's, whose revision the page would save under, and a core whose
/// host runs no query says so.
#[test]
fn a_database_is_not_listed_as_data_and_a_host_without_the_program_reads_none() {
    let (mut h, _) = desk(Vec::new());
    h.s.file("root/apps/desk/data/in/readings.db-wal", "log");
    let state = h.ok("app.state", json!({"ref": DESK}));
    let files: Vec<&str> = state["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["data/notes.json"]);
    h.d.query = None;
    let (guest, _) = open_guest(&h, DESK);
    assert_eq!(why(query(&h, &guest, "readings")).0, "unsupported");
}

/// A request stopped while its statement runs has the host end the
/// program, and answers that it stopped, never the rows: a device's guest
/// hears no more once the device's record changed.
#[test]
fn a_stopped_query_ends_its_program_and_answers_no_rows() {
    let (mut h, _) = desk(Vec::new());
    let (guest, _) = open_guest(&h, DESK);
    let ctx = Ctx::background();
    let (stopping, seen) = (ctx.clone(), Arc::new(Mutex::new(Vec::new())));
    let kept = Arc::clone(&seen);
    h.d = h.d.with_query(move |_, _, goes_on| {
        let before = goes_on();
        stopping.cancel();
        kept.lock().unwrap().push((before, goes_on()));
        Ok(ROWS.as_bytes().to_vec())
    });
    let asked = json!({"name": "arti_query", "arguments": {"app": DESK, "database": "readings", "sql": "select 1"}});
    let answer = answered(&h, &ctx, &guest, "tool.call", &asked);
    assert_eq!(answer["error"]["data"]["detail"], "cancelled", "{answer}");
    assert_eq!(seen.lock().unwrap().as_slice(), [(true, false)]);
}
