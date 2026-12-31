//! `artidir take` and `artidir settle` end to end (`spec/cli.md` §1, §2.4):
//! an outbox file taken once and settled, the receipts kept as the format
//! rules them, every exit code, and two takers that never get one file.
//! Reports are pinned by goldens in `hosts/cli/testdata/golden/`.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{Scratch, text};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output};
use std::time::Duration;

const NOW: &str = "2026-12-19T10:00:00Z";
const DESK: &str = "main:apps/desk";

// The id of an answer to an item at a digest (`spec/format.md` §3.5): `a-`
// and the first 32 hexadecimal digits of the SHA-256 of the item, one zero
// byte, and the digest. Worked out with Python's hashlib, which gives the
// format's own examples too (`run-42` at `sha256:9f2c` is
// `a-72449e00c33658fb97246f6bf6663dd5`); the CLI holds no SHA-256, and
// the core's shape refuses a take of any other.
/// `run-1` at `d1`.
const RUN1_D1: &str = "a-4fe0b97154d920a6eb8218f7d75e70b9";
/// `run-1` at `d0`.
const RUN1_D0: &str = "a-91611b636db9f12133aff20977f56a59";
/// `run-2` at `d1`.
const RUN2_D1: &str = "a-d995a4832c1704dfe79949b3cb420d5c";
/// `run-3` at `d3`.
const RUN3_D3: &str = "a-fee9f1f1b3a6e2427448fc7bab289c6f";

fn golden(name: &str, value: &str) {
    insta::with_settings!({
        snapshot_path => "../testdata/golden",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(name, value);
    });
}

/// A workspace with one app, `apps/desk`, whose manifest names an outbox,
/// its receipts, and a waiting file.
fn desk() -> Scratch {
    let s = Scratch::empty("take");
    s.file("ws/apps/desk/app.html", "<!doctype html><p>desk</p>");
    s.file(
        "ws/apps/desk/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" }, "waiting": { "file": "waiting.json" } }"#,
    );
    s
}

/// Writes the outbox file `id` as the page would: once, with its envelope.
fn ask(s: &Scratch, id: &str, at: &str, kind: &str, more: Value) {
    let mut file = json!({ "version": 1, "id": id, "at": at, "kind": kind });
    for (key, value) in more.as_object().unwrap() {
        file[key] = value.clone();
    }
    s.file(
        &format!("ws/apps/desk/data/outbox/{id}.json"),
        &format!("{}\n", serde_json::to_string_pretty(&file).unwrap()),
    );
}

fn receipts(s: &Scratch) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(s.0.join("ws/apps/desk/data/receipts.json")).unwrap(),
    )
    .unwrap()
}

/// Each receipt's id and status, in the file's order.
fn statuses(s: &Scratch) -> Vec<(String, String)> {
    receipts(s)["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["id"].as_str().unwrap().to_owned(),
                i["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// A `--json` outcome: its exit code, nothing on standard error, path-free.
fn report(s: &Scratch, output: &Output, code: i32) -> Value {
    assert_eq!(output.status.code(), Some(code), "{}", text(&output.stderr));
    assert_eq!(text(&output.stderr), "", "nothing on standard error");
    let stdout = text(&output.stdout);
    assert!(
        !stdout.contains(&s.0.display().to_string()),
        "path-free: {stdout}"
    );
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["reportVersion"], 1);
    value
}

/// `spec/cli.md` §2.4: the oldest by `at`, then by name, is taken once and
/// left `pending`; it is printed as it is; nothing more waits; and settle
/// says what became of it, only of a `pending` receipt.
#[test]
fn take_gives_the_oldest_file_once_and_settle_says_what_became_of_it() {
    let s = desk();
    ask(
        &s,
        "m-2",
        "2026-12-19T12:50:00+03:00",
        "message",
        json!({ "text": "Run the tests again" }),
    );
    ask(
        &s,
        "m-1",
        "2026-12-19T09:55:00Z",
        "message",
        json!({ "text": "And the docs" }),
    );
    let first = s.artidir(
        &[
            "take",
            "apps/desk",
            "--json",
            "--now",
            NOW,
            "--by",
            "desk-worker",
        ],
        "",
    );
    let first = report(&s, &first, 0);
    assert_eq!(first["id"], "m-2", "09:50Z is older than 09:55Z");
    golden("take.json", &serde_json::to_string_pretty(&first).unwrap());
    assert_eq!(
        first["content"],
        std::fs::read_to_string(s.0.join("ws/apps/desk/data/outbox/m-2.json")).unwrap()
    );
    assert_eq!(
        receipts(&s)["items"],
        json!([{ "id": "m-2", "status": "pending", "at": NOW, "by": "desk-worker" }])
    );

    // Without --json, the file as it is; the writer from ARTIDIR_BY.
    let second = s.artidir_with(
        &["take", DESK, "--now", "2026-12-19T10:00:02Z"],
        "",
        &[("ARTIDIR_BY", "desk-worker")],
    );
    assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr));
    assert_eq!(
        second.stdout,
        std::fs::read(s.0.join("ws/apps/desk/data/outbox/m-1.json")).unwrap()
    );
    assert_eq!(
        receipts(&s)["items"],
        json!([
            { "id": "m-1", "status": "pending", "at": "2026-12-19T10:00:02Z", "by": "desk-worker" },
            { "id": "m-2", "status": "pending", "at": NOW, "by": "desk-worker" },
        ]),
        "a pending receipt is left as it was, and its file not taken again"
    );

    // Nothing more waits: exit 1, not_found, and nothing written.
    let before = std::fs::read(s.0.join("ws/apps/desk/data/receipts.json")).unwrap();
    let none = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
    let none = report(&s, &none, 1);
    assert_eq!(
        none["error"],
        json!({ "reason": "not_found", "ref": "main:apps/desk/data/outbox" })
    );
    let text_none = s.artidir(&["take", DESK], "");
    assert_eq!(text_none.status.code(), Some(1));
    assert_eq!(
        text(&text_none.stderr),
        "artidir take: not_found: nothing to take in main:apps/desk/data/outbox\n"
    );
    assert_eq!(
        std::fs::read(s.0.join("ws/apps/desk/data/receipts.json")).unwrap(),
        before,
        "every pending stays as it is"
    );

    let settled = s.artidir(
        &[
            "settle",
            DESK,
            "m-2",
            "done",
            "--note",
            "12 passed",
            "--json",
            "--now",
            "2026-12-19T10:00:04Z",
        ],
        "",
    );
    let settled = report(&s, &settled, 0);
    golden(
        "settle.json",
        &serde_json::to_string_pretty(&settled).unwrap(),
    );
    let text_settle = s.artidir(
        &[
            "settle",
            DESK,
            "m-1",
            "failed",
            "--now",
            "2026-12-19T10:00:05Z",
        ],
        "",
    );
    assert_eq!(
        text_settle.status.code(),
        Some(0),
        "{}",
        text(&text_settle.stderr)
    );
    let file = std::fs::read_to_string(s.0.join("ws/apps/desk/data/receipts.json")).unwrap();
    assert!(text(&text_settle.stdout).starts_with("sha256:"));
    golden("receipts.json", &file);

    // Only a pending receipt is settled.
    let again = s.artidir(&["settle", DESK, "m-2", "failed", "--json"], "");
    let again = report(&s, &again, 1);
    assert_eq!(again["error"]["reason"], "conflict");
    assert_eq!(again["error"]["current"]["content"], file);
    golden(
        "settle-refused.json",
        &serde_json::to_string_pretty(&again).unwrap(),
    );
    let never = s.artidir(&["settle", DESK, "m-9", "done"], "");
    assert_eq!(never.status.code(), Some(1));
    assert_eq!(
        text(&never.stderr).lines().next().unwrap(),
        "artidir settle: conflict: m-9 has no receipt"
    );
    let twice = s.artidir(&["settle", DESK, "m-1", "done"], "");
    assert!(
        text(&twice.stderr).starts_with("artidir settle: conflict: m-1 is failed, not pending"),
        "{}",
        text(&twice.stderr)
    );

    // History keeps who took and who settled, as put --by does.
    let records: Vec<String> = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(
        records
            .iter()
            .any(|r| r.contains(r#""principal":"cli""#) && r.contains(r#""by":"desk-worker""#)),
        "{records:?}"
    );
}

/// `spec/cli.md` §2.4: on the way to the file it takes, `take` settles
/// `refused` each file that is not its shape, whatever its kind, and
/// `expired` one too old or an answer to what no longer waits as it was
/// shown; a file whose name is no id is left as it is; and `--kind` takes
/// only the kinds it names.
#[test]
fn a_file_not_its_shape_is_refused_and_one_too_old_or_answering_what_changed_expires() {
    let s = desk();
    s.file(
        "ws/apps/desk/data/waiting.json",
        &json!({ "version": 1, "items": [
            { "id": "run-2", "digest": "d2", "since": NOW, "title": "Run it?", "kind": "allow" },
            { "id": "run-3", "digest": "d3", "since": NOW, "title": "Which?", "kind": "choose", "options": [{ "id": "a", "text": "A" }] }
        ] })
        .to_string(),
    );
    s.file("ws/apps/desk/data/outbox/broken.json", "{ not json");
    s.file(
        "ws/apps/desk/data/outbox/named.json",
        r#"{ "version": 1, "id": "other", "at": "2026-12-19T09:00:00Z", "kind": "message" }"#,
    );
    s.file("ws/apps/desk/data/outbox/Upper.json", "{}");
    s.file("ws/apps/desk/data/outbox/notes.txt", "not an outbox file");
    ask(&s, "old", "2026-12-17T09:00:00Z", "message", json!({}));
    ask(
        &s,
        RUN1_D1,
        "2026-12-19T09:01:00Z",
        "answer",
        json!({ "item": "run-1", "digest": "d1", "allow": true }),
    );
    ask(
        &s,
        RUN2_D1,
        "2026-12-19T09:02:00Z",
        "answer",
        json!({ "item": "run-2", "digest": "d1", "allow": true }),
    );
    ask(
        &s,
        RUN3_D3,
        "2026-12-19T09:03:00Z",
        "answer",
        json!({ "item": "run-3", "digest": "d3", "choice": ["a"] }),
    );
    ask(&s, "later", "2026-12-19T09:04:00Z", "message", json!({}));

    let answers = s.artidir(
        &[
            "take",
            DESK,
            "--kind",
            "answer",
            "--max-age",
            "P1D",
            "--json",
            "--now",
            NOW,
        ],
        "",
    );
    let answers = report(&s, &answers, 0);
    assert_eq!(answers["id"], RUN3_D3);
    let items = receipts(&s)["items"].clone();
    let note = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .map(|i| (i["status"].clone(), i["note"].clone()))
    };
    assert_eq!(
        note("broken"),
        Some((json!("refused"), json!("It is not JSON.")))
    );
    assert_eq!(
        note("named"),
        Some((json!("refused"), json!("Its id is not its name.")))
    );
    assert_eq!(
        note(RUN1_D1),
        Some((json!("expired"), json!("What it answers no longer waits.")))
    );
    assert_eq!(
        note(RUN2_D1),
        Some((
            json!("expired"),
            json!("What it answers changed after it was shown.")
        ))
    );
    assert_eq!(note(RUN3_D3), Some((json!("pending"), Value::Null)));
    assert_eq!(note("old"), None, "a message is not of the kinds named");
    assert_eq!(note("later"), None);
    assert_eq!(
        items.as_array().unwrap().len(),
        5,
        "Upper.json can have no receipt"
    );

    let messages = s.artidir(
        &["take", DESK, "--max-age", "P1D", "--json", "--now", NOW],
        "",
    );
    let messages = report(&s, &messages, 0);
    assert_eq!(messages["id"], "later");
    assert_eq!(
        note_of(&s, "old"),
        Some((json!("expired"), json!("It was older than P1D when taken.")))
    );
    let none = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
    assert_eq!(report(&s, &none, 1)["error"]["reason"], "not_found");
    assert!(s.0.join("ws/apps/desk/data/outbox/Upper.json").exists());
}

/// `spec/cli.md` §2.4 and `spec/format.md` §3.5: a carrier takes an answer
/// only from a file whose id is the one its item and digest give. Every
/// door refuses another; one put on the disk past them `take` settles
/// `refused`, whatever kinds it takes, and so a file named as an answer
/// that is not one. The answer under its own id is taken.
#[test]
fn an_answer_is_taken_only_under_the_id_its_item_and_digest_give() {
    let s = desk();
    s.file(
        "ws/apps/desk/data/waiting.json",
        r#"{ "version": 1, "items": [{ "id": "run-1", "digest": "d1", "since": "2026-12-19T09:00:00Z", "title": "Run it", "kind": "allow" }] }"#,
    );
    let answer = |allow: bool| json!({ "item": "run-1", "digest": "d1", "allow": allow });
    // The door refuses a made-up id.
    let made_up = json!({ "version": 1, "id": "a-1", "at": "2026-12-19T09:00:00Z", "kind": "answer", "item": "run-1", "digest": "d1", "allow": true });
    let put = s.artidir(
        &[
            "put",
            "main:apps/desk/data/outbox/a-1.json",
            "--create",
            "--json",
        ],
        &made_up.to_string(),
    );
    let put = report(&s, &put, 1);
    assert_eq!(put["error"]["reason"], "schema_violation", "{put}");
    assert_eq!(put["error"]["pointer"], "/id");
    assert!(!s.0.join("ws/apps/desk/data/outbox/a-1.json").exists());

    // Past the doors: a made-up id, another answer's id, and a file named
    // as an answer that is not one, each before the answer itself.
    ask(&s, "a-1", "2026-12-19T09:00:00Z", "answer", answer(true));
    ask(&s, RUN1_D0, "2026-12-19T09:00:01Z", "answer", answer(true));
    let not_one = "a-00000000000000000000000000000000";
    ask(&s, not_one, "2026-12-19T09:00:02Z", "message", json!({}));
    ask(&s, RUN1_D1, "2026-12-19T09:00:03Z", "answer", answer(false));
    let taken = s.artidir(
        &["take", DESK, "--kind", "answer", "--json", "--now", NOW],
        "",
    );
    let taken = report(&s, &taken, 0);
    assert_eq!(taken["id"], RUN1_D1);
    let not_its_own = Some((
        json!("refused"),
        json!("Its id is not the one its item and digest give."),
    ));
    assert_eq!(note_of(&s, "a-1"), not_its_own);
    assert_eq!(note_of(&s, RUN1_D0), not_its_own);
    assert_eq!(
        note_of(&s, not_one),
        Some((
            json!("refused"),
            json!("It is named as an answer and is not one.")
        ))
    );
    assert_eq!(note_of(&s, RUN1_D1), Some((json!("pending"), Value::Null)));
}

fn note_of(s: &Scratch, id: &str) -> Option<(Value, Value)> {
    receipts(s)["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .map(|i| (i["status"].clone(), i["note"].clone()))
}

/// `spec/cli.md` §2.4: an answer is given only while what it answers waits
/// in a waiting file that is its shape; with none it expires.
#[test]
fn an_answer_expires_when_no_waiting_file_can_say_what_it_answers() {
    let s = desk();
    ask(
        &s,
        RUN1_D1,
        "2026-12-19T09:00:00Z",
        "answer",
        json!({ "item": "run-1", "digest": "d1", "allow": false }),
    );
    let none = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
    assert_eq!(report(&s, &none, 1)["error"]["reason"], "not_found");
    assert_eq!(
        note_of(&s, RUN1_D1),
        Some((json!("expired"), json!("Nothing waits for an answer.")))
    );
    ask(
        &s,
        RUN1_D0,
        "2026-12-19T09:00:00Z",
        "answer",
        json!({ "item": "run-1", "digest": "d0", "allow": true }),
    );
    s.file(
        "ws/apps/desk/data/waiting.json",
        r#"{ "version": 1, "items": [{ "id": "run-1", "digest": "d1" }] }"#,
    );
    let none = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
    assert_eq!(report(&s, &none, 1)["error"]["reason"], "not_found");
    assert_eq!(
        note_of(&s, RUN1_D0),
        Some((
            json!("expired"),
            json!("The waiting file is not JSON, or not its shape.")
        ))
    );
}

/// `spec/cli.md` §2.4: a waiting file that cannot be read now — a folder,
/// a link out of the app, a file the system refuses — says nothing of an
/// answer. No receipt is written for it, and a later take gives it once
/// the file can be read.
#[test]
fn an_answer_waits_while_its_waiting_file_cannot_be_read_now() {
    let s = desk();
    s.file("ws/apps/other/app.html", "<!doctype html><p>other</p>");
    s.file(
        "ws/apps/other/data/waiting.json",
        r#"{ "version": 1, "items": [{ "id": "run-1", "digest": "d1", "since": "2026-12-19T09:00:00Z", "title": "Run it", "kind": "allow" }] }"#,
    );
    ask(
        &s,
        RUN1_D1,
        "2026-12-19T09:00:00Z",
        "answer",
        json!({ "item": "run-1", "digest": "d1", "allow": true }),
    );
    let waiting = s.0.join("ws/apps/desk/data/waiting.json");
    type Make<'a> = Box<dyn Fn() + 'a>;
    let mut cases: Vec<(&str, Make)> = vec![
        (
            "a folder",
            Box::new(|| std::fs::create_dir_all(&waiting).unwrap()),
        ),
        (
            "a link into another app",
            Box::new(|| {
                std::os::unix::fs::symlink("../../other/data/waiting.json", &waiting).unwrap()
            }),
        ),
    ];
    // Root reads a file whatever its mode: the case is only true for others.
    let refused = || {
        s.file(
            "ws/apps/desk/data/waiting.json",
            r#"{ "version": 1, "items": [{ "id": "run-1", "digest": "d1", "since": "2026-12-19T09:00:00Z", "title": "Run it", "kind": "allow" }] }"#,
        );
        std::fs::set_permissions(&waiting, std::fs::Permissions::from_mode(0o000)).unwrap();
    };
    refused();
    let unprivileged = std::fs::read(&waiting).is_err();
    std::fs::set_permissions(&waiting, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::remove_file(&waiting).unwrap();
    if unprivileged {
        cases.push(("a file the system refuses", Box::new(refused)));
    }
    for (case, make) in &cases {
        make();
        let none = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
        assert_eq!(
            report(&s, &none, 1)["error"]["reason"],
            "not_found",
            "{case}"
        );
        assert!(
            !s.0.join("ws/apps/desk/data/receipts.json").exists(),
            "{case}: no receipt"
        );
        if waiting.is_dir() {
            std::fs::remove_dir(&waiting).unwrap();
        } else {
            let _ = std::fs::set_permissions(&waiting, std::fs::Permissions::from_mode(0o644));
            std::fs::remove_file(&waiting).unwrap();
        }
    }
    assert_eq!(
        std::fs::read_to_string(s.0.join("ws/apps/other/data/waiting.json")).unwrap(),
        r#"{ "version": 1, "items": [{ "id": "run-1", "digest": "d1", "since": "2026-12-19T09:00:00Z", "title": "Run it", "kind": "allow" }] }"#,
        "the other app's file is as it was"
    );
    s.file(
        "ws/apps/desk/data/waiting.json",
        r#"{ "version": 1, "items": [{ "id": "run-1", "digest": "d1", "since": "2026-12-19T09:00:00Z", "title": "Run it", "kind": "allow" }] }"#,
    );
    let given = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
    assert_eq!(
        report(&s, &given, 0)["id"],
        RUN1_D1,
        "given once it can be read"
    );
}

/// `spec/cli.md` §2.4: while 200 outbox files have receipts none is taken;
/// once the page removes one, its receipt makes room, and only a receipt
/// whose file is gone is dropped.
#[test]
fn while_200_outbox_files_have_receipts_none_is_taken() {
    let s = desk();
    let mut items = Vec::new();
    for n in 0..200 {
        let id = format!("r{n:03}");
        ask(&s, &id, "2026-12-18T09:00:00Z", "message", json!({}));
        items.push(json!({ "id": id, "status": "done", "at": "2026-12-18T09:00:01Z" }));
    }
    items.reverse();
    s.file(
        "ws/apps/desk/data/receipts.json",
        &json!({ "version": 1, "items": items }).to_string(),
    );
    ask(&s, "new", NOW, "message", json!({}));
    let full = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
    let full = report(&s, &full, 1);
    assert_eq!(
        (&full["error"]["reason"], &full["error"]["limit"]),
        (&json!("too_large"), &json!(200))
    );
    assert!(
        full["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("Open the app"),
        "{full}"
    );
    assert!(
        full["error"].get("cap").is_none(),
        "limits.md names no such cap"
    );
    assert_eq!(receipts(&s)["items"].as_array().unwrap().len(), 200);

    std::fs::remove_file(s.0.join("ws/apps/desk/data/outbox/r005.json")).unwrap();
    let taken = s.artidir(&["take", DESK, "--json", "--now", NOW], "");
    assert_eq!(report(&s, &taken, 0)["id"], "new");
    let ids: Vec<String> = statuses(&s).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids.len(), 200);
    assert_eq!(ids[0], "new", "the newest first");
    assert!(
        !ids.contains(&"r005".to_owned()),
        "the receipt whose file is gone"
    );
}

/// `spec/cli.md` §2.4: two takers at once never get one file. Each loops
/// until nothing waits, paced as a worker that does its work between takes
/// is; together they take every file once. A file for two takes it once.
#[test]
fn two_takers_never_get_one_file() {
    let s = desk();
    let all: BTreeSet<String> = (0..16).map(|n| format!("m-{n:02}")).collect();
    for (n, id) in all.iter().enumerate() {
        ask(
            &s,
            id,
            &format!("2026-12-19T09:{n:02}:00Z"),
            "message",
            json!({}),
        );
    }
    let taker = || {
        let mut taken = Vec::new();
        loop {
            let out = s.artidir(&["take", DESK, "--json"], "");
            match out.status.code() {
                Some(0) => {
                    let got: Value = serde_json::from_slice(&out.stdout).unwrap();
                    taken.push(got["id"].as_str().unwrap().to_owned());
                    std::thread::sleep(Duration::from_millis(15));
                }
                Some(1) => {
                    let got: Value = serde_json::from_slice(&out.stdout).unwrap();
                    assert_eq!(got["error"]["reason"], "not_found", "{got}");
                    return taken;
                }
                other => panic!("{other:?}: {}", text(&out.stderr)),
            }
        }
    };
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(taker);
        let b = scope.spawn(taker);
        (a.join().unwrap(), b.join().unwrap())
    });
    let one: BTreeSet<String> = a.iter().cloned().collect();
    let other: BTreeSet<String> = b.iter().cloned().collect();
    assert_eq!(
        one.len() + other.len(),
        a.len() + b.len(),
        "none twice by one taker"
    );
    assert!(one.is_disjoint(&other), "{a:?} {b:?}");
    assert_eq!(&one | &other, all);
    let receipts = statuses(&s);
    assert_eq!(receipts.len(), 16);
    assert!(receipts.iter().all(|(_, status)| status == "pending"));

    for round in 0..4 {
        let id = format!("solo-{round}");
        ask(&s, &id, NOW, "message", json!({}));
        let codes = std::thread::scope(|scope| {
            let takers: Vec<_> = (0..2)
                .map(|_| scope.spawn(|| s.artidir(&["take", DESK, "--json"], "")))
                .collect();
            let mut codes: Vec<i32> = takers
                .into_iter()
                .map(|t| t.join().unwrap().status.code().unwrap())
                .collect();
            codes.sort_unstable();
            codes
        });
        assert_eq!(
            codes,
            [0, 1],
            "round {round}: one takes it, the other finds nothing"
        );
    }
}

/// `spec/cli.md` §3: each refusal its exit code — 2 for a usage error, 1
/// for what take and settle refuse, 3 without machine state.
#[test]
fn every_refusal_has_its_exit_code() {
    let s = desk();
    ask(&s, "m-1", NOW, "message", json!({}));
    for (args, why) in [
        (vec!["take", DESK, "--kind", "Message"], "--kind"),
        (vec!["take", DESK, "--max-age", "1d"], "--max-age"),
        (vec!["take", DESK, "--now", "yesterday"], "--now"),
        (vec!["settle", DESK, "M-1", "done"], "id"),
        (vec!["settle", DESK, "m-1", "pending"], "pending"),
        (vec!["settle", DESK, "m-1"], "status"),
        (
            vec!["take", DESK, "--json", "--source", "nonsense"],
            "--source",
        ),
    ] {
        let out = s.artidir(&args, "");
        assert_eq!(out.status.code(), Some(2), "{why}: {}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            "",
            "{why}: a usage error is text on standard error"
        );
    }

    // An argument that is no app with an outbox and its receipts.
    s.file("ws/apps/plain/app.html", "<p>");
    s.file("ws/apps/half/app.html", "<p>");
    s.file(
        "ws/apps/half/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox" } }"#,
    );
    s.file("ws/apps/broken/app.html", "<p>");
    s.file(
        "ws/apps/broken/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "../out", "receipts": "r.json" } }"#,
    );
    s.file(
        "ws/shelf/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "r.json" } }"#,
    );
    for app in [
        "main:apps/plain",
        "main:apps/half",
        "main:apps/broken",
        "main:shelf",
    ] {
        for verb in [
            vec!["take", app, "--json"],
            vec!["settle", app, "m-1", "done", "--json"],
        ] {
            let out = report(&s, &s.artidir(&verb, ""), 1);
            assert_eq!(out["error"]["reason"], "unsupported", "{verb:?}");
            assert!(
                out["error"]["hint"]
                    .as_str()
                    .unwrap()
                    .contains("artidir check"),
                "{verb:?}"
            );
        }
    }
    let missing = report(&s, &s.artidir(&["take", "main:apps/none", "--json"], ""), 1);
    assert_eq!(missing["error"]["reason"], "not_found");
    let outside = s.0.join("elsewhere");
    let outside = report(
        &s,
        &s.artidir(&["take", outside.to_str().unwrap(), "--json"], ""),
        1,
    );
    assert_eq!(outside["error"]["reason"], "unavailable");
    let unknown = report(
        &s,
        &s.artidir(
            &["settle", "nowhere:apps/desk", "m-1", "done", "--json"],
            "",
        ),
        1,
    );
    assert_eq!(unknown["error"]["reason"], "invalid_ref");

    // Receipts that are not JSON, or not their shape, stop both verbs and
    // stay as they are.
    for (bytes, reason) in [
        ("{ \"version\": 1, \"items\": [", "invalid_json"),
        (
            "{ \"version\": 1, \"items\": [{ \"id\": \"m-1\", \"status\": \"working\", \"at\": \"2026-12-19T10:00:00Z\" }] }",
            "schema_violation",
        ),
    ] {
        s.file("ws/apps/desk/data/receipts.json", bytes);
        for verb in [
            vec!["take", DESK, "--json"],
            vec!["settle", DESK, "m-1", "done", "--json"],
        ] {
            let out = report(&s, &s.artidir(&verb, ""), 1);
            assert_eq!(out["error"]["reason"], reason, "{verb:?}");
            assert!(
                out["error"]["hint"]
                    .as_str()
                    .unwrap()
                    .contains("artidir check")
            );
        }
        assert_eq!(
            std::fs::read_to_string(s.0.join("ws/apps/desk/data/receipts.json")).unwrap(),
            bytes
        );
    }
    let at = report(&s, &s.artidir(&["take", DESK, "--json"], ""), 1);
    assert_eq!(at["error"]["pointer"], "/items/0/status");
    s.file(
        "ws/apps/desk/data/receipts.json",
        "{ \"version\": 1,\n  \"items\": [ oops ] }",
    );
    let offset = report(&s, &s.artidir(&["take", DESK, "--json"], ""), 1);
    assert_eq!(offset["error"]["offset"], 29, "the o of oops: {offset}");

    // Without a home folder or ARTIDIR_STATE_DIR there is no machine state.
    for args in [
        vec!["take", DESK, "--json"],
        vec!["settle", DESK, "m-1", "done"],
    ] {
        let homeless = Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(&args)
            .env_remove("HOME")
            .env_remove("ARTIDIR_STATE_DIR")
            .env_remove("ARTIDIR_WORKSPACE")
            .output()
            .unwrap();
        assert_eq!(
            homeless.status.code(),
            Some(3),
            "{args:?}: {}",
            text(&homeless.stderr)
        );
    }
}

/// `spec/cli.md` §2.4: `settle` with no receipts file sets nothing and
/// makes none; `--by` names who settled; receipts that are a link out of
/// the app are refused to both verbs and what the link reaches is left as
/// it was; a link to nothing is named for what it is; and a report the
/// output cannot take is exit 3, the receipt it wrote kept.
#[test]
fn links_a_missing_file_and_a_closed_output_are_answered_for_what_they_are() {
    let s = desk();
    ask(&s, "m-1", NOW, "message", json!({}));
    let receipts_at = s.0.join("ws/apps/desk/data/receipts.json");
    let none = report(
        &s,
        &s.artidir(&["settle", DESK, "m-1", "done", "--json"], ""),
        1,
    );
    assert_eq!(none["error"]["reason"], "conflict");
    assert!(none["error"].get("current").is_none(), "{none}");
    assert!(!receipts_at.exists(), "settle makes no receipts file");

    // Receipts that are a link into another app.
    s.file("ws/apps/other/app.html", "<!doctype html><p>other</p>");
    let theirs = r#"{ "version": 1, "items": [{ "id": "m-1", "status": "pending", "at": "2026-12-19T10:00:00Z" }] }"#;
    s.file("ws/apps/other/data/r.json", theirs);
    std::os::unix::fs::symlink("../../other/data/r.json", &receipts_at).unwrap();
    for verb in [
        vec!["take", DESK, "--json", "--now", NOW],
        vec!["settle", DESK, "m-1", "done", "--json", "--now", NOW],
    ] {
        let out = report(&s, &s.artidir(&verb, ""), 1);
        assert_eq!(out["error"]["reason"], "forbidden", "{verb:?}: {out}");
    }
    assert_eq!(
        std::fs::read_to_string(s.0.join("ws/apps/other/data/r.json")).unwrap(),
        theirs
    );

    // A link to nothing.
    std::fs::remove_file(&receipts_at).unwrap();
    std::os::unix::fs::symlink("nowhere.json", &receipts_at).unwrap();
    let stands = report(
        &s,
        &s.artidir(&["take", DESK, "--json", "--now", NOW], ""),
        1,
    );
    assert_eq!(
        stands["error"]["reason"], "exists",
        "not a conflict: {stands}"
    );
    assert_eq!(stands["error"]["ref"], "main:apps/desk/data/receipts.json");
    assert!(!s.0.join("ws/apps/desk/data/nowhere.json").exists());
    std::fs::remove_file(&receipts_at).unwrap();

    // `--by` on settle names who settled it.
    let taken = s.artidir(&["take", DESK, "--now", NOW, "--by", "taker"], "");
    assert_eq!(taken.status.code(), Some(0), "{}", text(&taken.stderr));
    let settled = s.artidir(
        &[
            "settle",
            DESK,
            "m-1",
            "done",
            "--now",
            NOW,
            "--by",
            "settler\u{202e}",
        ],
        "",
    );
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr));
    assert_eq!(receipts(&s)["items"][0]["by"], "settler");

    // An output closed before what a verb prints: exit 3, and what it
    // wrote stays — each report, text and JSON, and a refusal.
    ask(&s, "m-2", NOW, "message", json!({}));
    ask(&s, "m-3", "2026-12-19T10:00:01Z", "message", json!({}));
    let closed = |args: &[&str]| {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(args)
            .current_dir(s.0.join("ws"))
            .env("ARTIDIR_STATE_DIR", s.0.join("state"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
            .stdout(writer)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(3),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert!(!text(&out.stderr).contains("panicked"), "{args:?}");
    };
    closed(&["take", DESK, "--now", NOW]);
    closed(&["take", DESK, "--now", NOW, "--json"]);
    closed(&["take", DESK, "--now", NOW, "--json"]);
    closed(&["settle", DESK, "m-2", "done", "--now", NOW]);
    closed(&["settle", DESK, "m-3", "failed", "--now", NOW, "--json"]);
    closed(&["settle", DESK, "m-3", "done", "--now", NOW, "--json"]);
    let items = receipts(&s)["items"].clone();
    let status = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == id)
            .map(|item| item["status"].clone())
    };
    assert_eq!(status("m-2"), Some(json!("done")), "{items}");
    assert_eq!(status("m-3"), Some(json!("failed")), "{items}");
}

/// `spec/cli.md` §2.4: what a verb does not set keeps its text — the
/// file's other members, in their order, each receipt it does not change,
/// and the members of the one it settles — though a number is past what a
/// double holds.
#[test]
fn what_the_verbs_do_not_set_keeps_its_text() {
    let s = desk();
    ask(&s, "m-1", NOW, "message", json!({}));
    let old = r#"{"id":"o-1","status":"done","at":"2026-12-19T09:00:00Z","big":1234567890123456789012345,"z":1.50,"a":0}"#;
    s.file(
        "ws/apps/desk/data/receipts.json",
        &format!(
            "{{ \"mine\": 1234567890123456789012345, \"version\": 1, \"items\": [{old}], \"after\": [3, 2, 1] }}"
        ),
    );
    let taken = s.artidir(&["take", DESK, "--now", NOW], "");
    assert_eq!(taken.status.code(), Some(0), "{}", text(&taken.stderr));
    let file = std::fs::read_to_string(s.0.join("ws/apps/desk/data/receipts.json")).unwrap();
    assert_eq!(
        file,
        format!(
            "{{\n  \"version\": 1,\n  \"items\": [\n    {{\"id\":\"m-1\",\"status\":\"pending\",\"at\":\"{NOW}\"}},\n    {old}\n  ],\n  \"mine\": 1234567890123456789012345,\n  \"after\": [3, 2, 1]\n}}\n"
        )
    );
    // A member of its own on the pending receipt stays through its settle.
    s.file(
        "ws/apps/desk/data/receipts.json",
        &file.replace(
            &format!("\"at\":\"{NOW}\"}}"),
            &format!("\"at\":\"{NOW}\",\"run\":98765432109876543210}}"),
        ),
    );
    let settled = s.artidir(&["settle", DESK, "m-1", "done", "--now", NOW], "");
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr));
    let file = std::fs::read_to_string(s.0.join("ws/apps/desk/data/receipts.json")).unwrap();
    assert!(
        file.contains(&format!(
            "{{\"id\":\"m-1\",\"status\":\"done\",\"at\":\"{NOW}\",\"run\":98765432109876543210}}"
        )),
        "{file}"
    );
    assert!(file.contains(old) && file.contains("\"mine\": 1234567890123456789012345"));
}

/// `spec/cli.md` §2.4: a receipt keeps the note and name as the shape
/// allows them: the note cut at 500 characters, the name without what
/// moves or hides text and cut at 64.
#[test]
fn a_receipt_keeps_its_note_and_name_as_the_shape_allows() {
    let s = desk();
    ask(&s, "m-1", NOW, "message", json!({}));
    let by = format!("desk\u{202e}{}", "w".repeat(80));
    let taken = s.artidir(&["take", DESK, "--by", &by, "--now", NOW], "");
    assert_eq!(taken.status.code(), Some(0), "{}", text(&taken.stderr));
    let item = &receipts(&s)["items"][0];
    assert_eq!(
        item["by"].as_str().unwrap(),
        format!("desk{}", "w".repeat(60))
    );
    let note = "é".repeat(700);
    let settled = s.artidir(&["settle", DESK, "m-1", "done", "--note", &note], "");
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr));
    let item = &receipts(&s)["items"][0];
    assert_eq!(item["note"].as_str().unwrap().chars().count(), 500);
    assert_eq!(
        item["by"].as_str().unwrap(),
        format!("desk{}", "w".repeat(60)),
        "kept from take"
    );
}

/// `spec/cli.md` §4: `ARTIDIR_RUN` names the run of the receipts' writes
/// `take` and `settle` make, so a run's receipts are undone with it.
#[test]
fn take_and_settle_name_the_run_artidir_run_names() {
    let s = desk();
    ask(&s, "m-1", "2026-12-19T09:50:00Z", "message", json!({}));
    let vars = [("ARTIDIR_RUN", "desk-run-7")];
    let taken = s.artidir_with(&["take", DESK, "--now", NOW], "", &vars);
    assert_eq!(taken.status.code(), Some(0), "{}", text(&taken.stderr));
    let settled = s.artidir_with(&["settle", DESK, "m-1", "done", "--now", NOW], "", &vars);
    assert_eq!(settled.status.code(), Some(0), "{}", text(&settled.stderr));
    let records: Vec<String> = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .filter(|r| r.contains("receipts.json"))
        .collect();
    assert_eq!(records.len(), 2, "{records:?}");
    assert!(
        records.iter().all(|r| r.contains(r#""run":"desk-run-7""#)),
        "{records:?}"
    );
}
