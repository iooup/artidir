//! A guest of the past (decision 49): `guest.open` with `at` reads its
//! app, its data, its bound folders, and its store as they were, never
//! guessed, and every channel that writes or reaches out is closed.

use super::*;
use crate::clock::fake::FakeClock;
use crate::fsroot::FsError;
use crate::rpc::codec::rfc3339;
use std::time::{Duration, SystemTime};

const MINUTE: Duration = Duration::from_secs(60);
const DESK: &str = "main:apps/desk";
const A: &str = "main:apps/desk/data/a.json";
const PAGE_V1: &str = "<p>v1</p>";
const PAGE_V2: &str = "<p>v2</p>";

/// A harness whose clock the test moves, on [`desk`].
fn lab() -> (Harness, Arc<FakeClock>) {
    lab_with(Some("state"))
}

/// [`lab`], with machine state in `state` under the scratch folder, or
/// none: no history then.
fn lab_with(state: Option<&str>) -> (Harness, Arc<FakeClock>) {
    let s = Scratch::new();
    desk(&s);
    let clock = Arc::new(FakeClock::at_day(DAY));
    let d = Dispatcher::with_clock(
        Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: s.root_path(),
            }],
            state: state.map(|state| s.path.join(state)),
            workspace: None,
        },
        clock.clone(),
    )
    .unwrap();
    (Harness { s, d }, clock)
}

/// An app `apps/desk` that asks for a host, a folder, and the waiting
/// list, and names an outbox; its data holds `a.json` and `b.md`; and a
/// folder `labs` outside it.
fn desk(s: &Scratch) {
    s.file("root/apps/desk/app.html", PAGE_V1);
    s.file(
        "root/apps/desk/arti.json",
        r#"{ "arti": 2, "network": ["api.example.com"], "folders": { "labs": {} },
             "outbox": { "folder": "outbox", "receipts": "receipts.json" },
             "waiting": { "file": "waiting.json" }, "catalog": { "waiting": {} } }"#,
    );
    s.file("root/apps/desk/data/a.json", "{\"n\":0}");
    s.file("root/apps/desk/data/b.md", "b0");
    s.file("root/labs/x.md", "x0");
}

/// The moment `minutes` after the clock's start, as the API names it.
fn moment(minutes: u64) -> String {
    rfc3339(SystemTime::UNIX_EPOCH + Duration::from_secs(DAY * 86_400 + minutes * 60))
}

/// Gives the desk its host, its folder, and its list, opens it as a guest
/// of now (the page seen at the start), and a minute later changes it:
/// `a.json` written, `new.json` made, `b.md` removed, the folder's file
/// written, and the page replaced. The clock then moves a minute more.
fn changed(h: &Harness, clock: &FakeClock) {
    h.ok("consent.grant", json!({"ref": DESK}));
    h.ok(
        "consent.bind",
        json!({"ref": DESK, "name": "labs", "folder": "main:labs"}),
    );
    h.ok(
        "consent.catalog",
        json!({"ref": DESK, "name": "waiting", "granted": true}),
    );
    open_guest(h, DESK);
    clock.advance(MINUTE);
    h.ok(
        "file.write",
        json!({"ref": A, "content": "{\"n\":1}", "baseRevision": revision_of("{\"n\":0}")}),
    );
    h.ok(
        "file.create",
        json!({"ref": "main:apps/desk/data/new.json", "content": "{}"}),
    );
    h.ok(
        "file.delete",
        json!({"ref": "main:apps/desk/data/b.md", "baseRevision": revision_of("b0")}),
    );
    h.ok(
        "file.write",
        json!({"ref": "main:labs/x.md", "content": "x1", "baseRevision": revision_of("x0")}),
    );
    h.ok(
        "file.write",
        json!({"ref": "main:apps/desk/app.html", "content": PAGE_V2, "baseRevision": revision_of(PAGE_V1)}),
    );
    clock.advance(MINUTE);
}

/// Opens the desk as it was at `at`, as the shell.
fn open_past(h: &Harness, at: &str) -> (Principal, Value) {
    let opened = h.ok("guest.open", json!({"ref": DESK, "at": at}));
    let instance = opened["instance"].as_str().unwrap().to_owned();
    (Principal::guest(&instance), opened)
}

/// `spec/refs-and-storage.md` §8: a page a program replaces on disk, held
/// before and found after, opens at each moment as the page of then, though
/// nobody opened the app in between.
#[test]
fn a_held_page_replaced_on_disk_opens_as_the_page_of_each_moment() {
    let (h, clock) = lab();
    let path = h.s.root_path();
    let target = crate::testing::main_ref("apps/desk/app.html");
    let look = |page: &str| {
        h.s.file("root/apps/desk/app.html", page);
        let history = h.d.history.as_ref().unwrap();
        history.hold(&Ctx::background(), &path, &target, Some(page.as_bytes()));
    };
    // The source's past begins with its first record.
    h.ok(
        "file.write",
        json!({"ref": A, "content": "{\"n\":1}", "baseRevision": revision_of("{\"n\":0}")}),
    );
    look(PAGE_V1);
    clock.advance(MINUTE * 2);
    look(PAGE_V2);
    clock.advance(MINUTE * 2);
    look("<p>v3</p>");
    clock.advance(MINUTE * 2);
    for (minute, page) in [(1, PAGE_V1), (3, PAGE_V2), (5, "<p>v3</p>")] {
        let at = moment(minute);
        let opened = h.as_(
            &Principal::shell(),
            "guest.open",
            json!({"ref": DESK, "at": at}),
        );
        let opened = opened.unwrap_or_else(|e| panic!("minute {minute}: {e:?}"));
        assert_eq!(
            opened["entry"]["revision"],
            revision_of(page),
            "minute {minute}"
        );
    }
}

fn reason(answer: &Result<Value, (String, Value)>) -> (String, Option<String>) {
    match answer {
        Ok(result) => panic!("answered {result}"),
        Err((why, data)) => (why.clone(), data["detail"].as_str().map(str::to_owned)),
    }
}

fn past() -> (String, Option<String>) {
    ("forbidden".to_owned(), Some("past".to_owned()))
}

fn gone() -> (String, Option<String>) {
    ("not_found".to_owned(), Some("gone".to_owned()))
}

/// A guest of the past holds no key: its contract binds none, its
/// InitialState grants none, `guest.key` refuses its instance, and
/// `arti_send` is refused it as every tool that is not a read.
#[test]
fn a_guest_of_the_past_holds_no_key() {
    const W: &str = "main:apps/w";
    let s = Scratch::new();
    s.file("root/apps/w/app.html", "<p>");
    s.file(
        "root/apps/w/arti.json",
        r#"{ "arti": 2, "network": ["a.example"], "keys": { "summaries": { "host": "a.example", "desc": "To summarize" } } }"#,
    );
    let clock = Arc::new(FakeClock::at_day(DAY));
    let d = Dispatcher::with_clock(
        Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: s.root_path(),
            }],
            state: Some(s.path.join("state")),
            workspace: None,
        },
        clock.clone(),
    )
    .unwrap();
    let h = Harness { s, d };
    h.ok("consent.grant", json!({"ref": W}));
    h.ok(
        "consent.bindKey",
        json!({"ref": W, "name": "summaries", "key": "work-key"}),
    );
    let key = |instance: &str| {
        h.as_(
            &Principal::shell(),
            "guest.key",
            json!({"instance": instance, "name": "summaries"}),
        )
    };
    let (now, _) = open_guest(&h, W);
    assert_eq!(key(&now.id).unwrap()["key"], "work-key", "a guest of now");
    clock.advance(MINUTE);
    let opened = h.ok("guest.open", json!({"ref": W, "at": moment(0)}));
    assert_eq!(
        opened["contract"]["keys"],
        json!([{"name": "summaries", "host": "a.example", "desc": "To summarize", "consent": "required"}])
    );
    assert!(!opened.to_string().contains("work-key"), "{opened}");
    let guest = Principal::guest(opened["instance"].as_str().unwrap());
    assert_eq!(reason(&key(&guest.id)), past(), "guest.key");
    let state = h.ok("app.state", json!({"ref": W, "at": moment(0)}));
    assert_eq!(
        state["keys"],
        json!([{"name": "summaries", "granted": false}])
    );
    let sent = tool(
        &h,
        &guest,
        "arti_send",
        json!({"app": W, "key": "summaries", "method": "GET", "path": "/"}),
    );
    assert_eq!(reason(&sent), past(), "arti_send");
}

/// `spec/format.md` §3.11: a database of the app's own is no more a file of
/// its data as it was than as it is.
#[test]
fn a_database_of_the_app_s_own_is_not_listed_as_it_was() {
    let (h, clock) = lab();
    h.s.file(
        "root/apps/desk/arti.json",
        r#"{"arti": 2, "databases": {"readings": {"file": "r.db"}}}"#,
    );
    h.s.file("root/apps/desk/data/r.db", "SQLite format 3\0");
    h.s.file("root/apps/desk/data/r.db-wal", "log");
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    let state = h.ok("app.state", json!({"ref": DESK, "at": moment(0)}));
    let files: Vec<&str> = state["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["data/a.json", "data/b.md"]);
}

/// Opens the desk as a guest of now, whose page is `page` (`app.html`, or
/// the file it links to), changes that page past the core a minute later
/// and opens it again, so artidir sees it, then opens the desk as it was
/// at the first moment and reads its page through `arti_read`.
fn changed_past_the_core(h: &Harness, clock: &FakeClock, page: &str) -> (Principal, Value) {
    open_guest(h, DESK);
    clock.advance(MINUTE);
    h.s.file(page, PAGE_V2);
    open_guest(h, DESK);
    clock.advance(MINUTE);
    let (guest, opened) = open_past(h, &moment(0));
    let html = opened["entry"]["html"].as_str().unwrap();
    assert!(html.contains(PAGE_V1) && !html.contains(PAGE_V2), "{html}");
    let read = tool(
        h,
        &guest,
        "arti_read",
        json!({"app": DESK, "file": "app.html"}),
    );
    assert_eq!(read.unwrap()["content"], PAGE_V1, "arti_read");
    (guest, opened)
}

/// A page changed past the core and seen since is the page artidir had at
/// the moment on every road a guest of then reads it by: its open,
/// `arti_read`, `arti_read_many`, and a listing agree.
#[test]
fn a_page_changed_past_the_core_is_one_page_on_every_road() {
    let (h, clock) = lab();
    let (guest, _) = changed_past_the_core(&h, &clock, "root/apps/desk/app.html");
    let many = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": DESK, "glob": "app.html"}),
    )
    .unwrap();
    assert_eq!(many["files"][0]["content"], PAGE_V1, "arti_read_many");
    assert_eq!(many["files"][0]["revision"], revision_of(PAGE_V1));
    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "glob": "app.html"}),
    )
    .unwrap();
    let entry = &listed["entries"][0];
    assert_eq!(entry["file"], "app.html");
    assert_eq!(
        entry["size"],
        PAGE_V1.len(),
        "listed with the kept bytes' size"
    );
    assert!(entry.get("modified").is_none(), "{entry}");
}

/// A page changed past the core and not seen since, though no record
/// follows the moment, is the page artidir had then on every road a guest
/// of then reads it by: its open, `arti_read`, `arti_read_many`, and a
/// listing agree.
#[test]
fn a_page_changed_past_the_core_and_not_seen_since_is_the_page_artidir_had() {
    let (h, clock) = lab();
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    h.s.file("root/apps/desk/app.html", PAGE_V2);
    clock.advance(MINUTE);
    let (guest, opened) = open_past(&h, &moment(0));
    let html = opened["entry"]["html"].as_str().unwrap();
    assert!(html.contains(PAGE_V1) && !html.contains(PAGE_V2), "{html}");
    assert_eq!(opened["entry"]["revision"], revision_of(PAGE_V1));
    let read = tool(
        &h,
        &guest,
        "arti_read",
        json!({"app": DESK, "file": "app.html"}),
    )
    .unwrap();
    assert_eq!(read["content"], PAGE_V1, "arti_read");
    let many = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": DESK, "glob": "app.html"}),
    )
    .unwrap();
    assert_eq!(many["files"][0]["content"], PAGE_V1, "arti_read_many");
    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "glob": "app.html"}),
    )
    .unwrap();
    assert_eq!(
        listed["entries"][0]["size"],
        PAGE_V1.len(),
        "listed with the kept bytes' size"
    );
    let (_, later) = open_past(&h, &moment(1));
    let html = later["entry"]["html"].as_str().unwrap();
    assert!(html.contains(PAGE_V1), "a moment after it, still: {html}");
}

/// A page removed past the core while a guest of the past has it open is
/// still the page artidir had: a read gives it, and a listing of the
/// moment holds it.
#[test]
fn a_page_removed_past_the_core_is_listed_as_artidir_had_it() {
    let (h, clock) = lab();
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    let (guest, _) = open_past(&h, &moment(0));
    std::fs::remove_file(h.s.path.join("root/apps/desk/app.html")).unwrap();
    let read = tool(
        &h,
        &guest,
        "arti_read",
        json!({"app": DESK, "file": "app.html"}),
    )
    .unwrap();
    assert_eq!(read["content"], PAGE_V1, "arti_read");
    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "glob": "app.html"}),
    )
    .unwrap();
    assert_eq!(listed["entries"][0]["file"], "app.html", "{listed}");
    assert_eq!(listed["entries"][0]["size"], PAGE_V1.len());
}

/// An app whose entry lies in its own `data/` gives it in the InitialState
/// of the past as the page artidir had then, as its open does.
#[test]
fn an_entry_in_its_apps_data_is_the_page_artidir_had_in_its_state() {
    const INNER: &str = "main:apps/inner";
    let (h, clock) = lab();
    h.s.file(
        "root/apps/inner/arti.json",
        r#"{ "arti": 2, "entry": "data/page.html" }"#,
    );
    h.s.file("root/apps/inner/data/page.html", PAGE_V1);
    open_guest(&h, INNER);
    clock.advance(MINUTE);
    h.s.file("root/apps/inner/data/page.html", PAGE_V2);
    clock.advance(MINUTE);
    let opened = h.ok("guest.open", json!({"ref": INNER, "at": moment(0)}));
    let html = opened["entry"]["html"].as_str().unwrap();
    assert!(html.contains(PAGE_V1), "{html}");
    let state = h.ok("app.state", json!({"ref": INNER, "at": moment(0)}));
    let page = state["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["file"] == "data/page.html")
        .unwrap_or_else(|| panic!("{state}"));
    assert_eq!(page["revision"], revision_of(PAGE_V1), "{state}");
}

/// Where history no longer keeps the page artidir had, a page changed past
/// the core since opens as `gone`, never as the page of now.
#[test]
fn a_page_changed_past_the_core_whose_bytes_are_not_kept_is_gone() {
    let (h, clock) = lab();
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    h.s.file("root/apps/desk/app.html", PAGE_V2);
    clock.advance(MINUTE);
    let kept = revision_of(PAGE_V1);
    std::fs::remove_file(
        h.s.path
            .join("state/history/bytes")
            .join(kept.strip_prefix("sha256:").unwrap()),
    )
    .unwrap();
    let (why, data) = h.fails("guest.open", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(
        (why.as_str(), data["detail"].as_str()),
        ("not_found", Some("gone"))
    );
}

/// Where the disk still holds the page artidir had, the page of the moment
/// is read from the disk, on its open and on a read, and nothing kept in
/// history is read.
#[test]
fn a_page_the_disk_still_holds_is_read_from_the_disk() {
    let (h, clock) = lab();
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    super::super::past::KEPT_READS.set(0);
    let (guest, opened) = open_past(&h, &moment(0));
    let html = opened["entry"]["html"].as_str().unwrap();
    assert!(html.contains(PAGE_V1), "{html}");
    assert_eq!(opened["entry"]["revision"], revision_of(PAGE_V1));
    let read = tool(
        &h,
        &guest,
        "arti_read",
        json!({"app": DESK, "file": "app.html"}),
    )
    .unwrap();
    assert_eq!(read["content"], PAGE_V1);
    assert_eq!(
        super::super::past::KEPT_READS.get(),
        0,
        "read from the disk"
    );
}

/// The page is the one artidir had however its entry is reached: through
/// a link in its folder, `guest.open` and `arti_read` agree too.
#[test]
fn a_page_reached_through_a_link_is_one_page_on_every_road() {
    let (h, clock) = lab();
    std::fs::remove_file(h.s.path.join("root/apps/desk/app.html")).unwrap();
    h.s.file("root/apps/desk/page/real.html", PAGE_V1);
    h.s.symlink("root/apps/desk/app.html", "page/real.html");
    let (_, opened) = changed_past_the_core(&h, &clock, "root/apps/desk/page/real.html");
    assert_eq!(opened["entry"]["ref"], "main:apps/desk/page/real.html");
}

#[test]
fn a_guest_of_the_past_opens_its_page_as_artidir_had_it_then() {
    let (h, clock) = lab();
    changed(&h, &clock);
    let seen_before = h.ok("history.list", json!({"ref": "main:apps/desk/app.html"}))["entries"]
        .as_array()
        .unwrap()
        .len();
    let (_, opened) = open_past(&h, &moment(0));
    let html = opened["entry"]["html"].as_str().unwrap();
    assert!(html.contains(PAGE_V1) && !html.contains(PAGE_V2), "{html}");
    assert_eq!(opened["entry"]["revision"], revision_of(PAGE_V1));
    assert_eq!(
        opened["past"],
        json!({"at": moment(0), "reach": moment(0)}),
        "held from the first record of the source, the page seen then"
    );
    assert!(html.contains("connect-src 'none'"), "no host");
    let contract = &opened["contract"];
    assert_eq!(contract["data"]["writable"], false);
    assert_eq!(contract["network"]["consent"], "required");
    assert_eq!(contract["catalog"][0]["consent"], "required", "no list");
    assert_eq!(
        contract["folders"],
        json!([{"name": "labs", "consent": "granted", "folder": "main:labs"}]),
        "a bound folder is read as it was"
    );
    let seen_after = h.ok("history.list", json!({"ref": "main:apps/desk/app.html"}))["entries"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(seen_after, seen_before, "the past records nothing");

    let (_, later) = open_past(&h, &moment(1));
    assert!(later["entry"]["html"].as_str().unwrap().contains(PAGE_V2));
    let (_, now) = open_guest(&h, DESK);
    assert!(now.get("past").is_none(), "a guest of now has no moment");
}

#[test]
fn a_guest_of_the_past_reads_and_lists_its_data_as_it_was() {
    let (h, clock) = lab();
    changed(&h, &clock);
    let (guest, _) = open_past(&h, &moment(0));
    let read = |file: &str| tool(&h, &guest, "arti_read", json!({"app": DESK, "file": file}));
    assert_eq!(read("data/a.json").unwrap()["content"], json!({"n": 0}));
    assert_eq!(
        read("data/a.json").unwrap()["revision"],
        revision_of("{\"n\":0}")
    );
    assert_eq!(read("data/b.md").unwrap()["content"], "b0", "removed since");
    assert_eq!(
        reason(&read("data/new.json")),
        ("not_found".to_owned(), None),
        "made since: not there then, and no guess"
    );
    assert_eq!(read("app.html").unwrap()["content"], PAGE_V1);

    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "glob": "data/**"}),
    )
    .unwrap();
    let files: Vec<&str> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["data", "data/a.json", "data/b.md"]);
    assert_eq!(listed["entries"][2]["size"], 2, "the kept bytes' size");

    let many = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": DESK, "glob": "data/*"}),
    )
    .unwrap();
    assert_eq!(
        many["files"],
        json!([
            {"file": "data/a.json", "content": {"n": 0}, "encoding": "json",
             "revision": revision_of("{\"n\":0}"), "state": "valid"},
            {"file": "data/b.md", "content": "b0", "encoding": "utf8",
             "revision": revision_of("b0"), "state": "valid"}
        ])
    );

    let state = h.ok("app.state", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(state["writable"], false);
    assert!(state.get("proposes").is_none());
    assert_eq!(
        state["files"],
        json!([
            {"file": "data/a.json", "revision": revision_of("{\"n\":0}"), "state": "valid", "writable": false},
            {"file": "data/b.md", "revision": revision_of("b0"), "state": "valid", "writable": false}
        ])
    );
    assert_eq!(state["folders"], json!([{"name": "labs", "granted": true}]));
    assert_eq!(
        state["catalog"],
        json!([{"name": "waiting", "granted": false}])
    );
    let (why, _) = h
        .as_(
            &Principal::mcp("c"),
            "app.state",
            json!({"ref": DESK, "at": moment(0)}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "the past is the shell's and a device's");
}

#[test]
fn a_bound_folder_is_read_as_it_was_and_never_written() {
    let (h, clock) = lab();
    changed(&h, &clock);
    let (guest, _) = open_past(&h, &moment(0));
    let read = tool(
        &h,
        &guest,
        "arti_read",
        json!({"app": DESK, "folder": "labs", "file": "x.md"}),
    )
    .unwrap();
    assert_eq!(read["content"], "x0");
    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "folder": "labs"}),
    )
    .unwrap();
    assert_eq!(listed["entries"][0]["file"], "x.md");
    assert_eq!(listed["entries"][0]["size"], 2);
    for (name, arguments) in [
        (
            "arti_save",
            json!({"app": DESK, "folder": "labs", "file": "x.md", "text": "y", "baseRevision": revision_of("x1")}),
        ),
        (
            "arti_delete",
            json!({"app": DESK, "folder": "labs", "file": "x.md", "baseRevision": revision_of("x1")}),
        ),
        (
            "arti_open",
            json!({"app": DESK, "folder": "labs", "file": "x.md"}),
        ),
    ] {
        assert_eq!(reason(&tool(&h, &guest, name, arguments)), past(), "{name}");
    }
    assert_eq!(h.s.text("root/labs/x.md").unwrap(), "x1");
}

/// A tool a guest of the past is refused is refused before its arguments
/// are judged; a tool it may call meets its schema as any call does.
#[test]
fn a_refused_tool_is_refused_before_its_arguments_are_judged() {
    let (h, clock) = lab();
    changed(&h, &clock);
    let (guest, _) = open_past(&h, &moment(0));
    for name in [
        "arti_save",
        "arti_delete",
        "arti_log",
        "arti_open",
        "no_such_tool",
    ] {
        assert_eq!(reason(&tool(&h, &guest, name, json!(1))), past(), "{name}");
    }
    let (why, _) = h
        .as_(
            &guest,
            "tool.call",
            json!({"name": "arti_read", "arguments": 1}),
        )
        .unwrap_err();
    assert_eq!(why, "invalid_params");
    let (why, _) = h
        .as_(&guest, "tool.call", json!({"name": 1, "arguments": {}}))
        .unwrap_err();
    assert_eq!(
        why, "invalid_params",
        "a name that is no name meets the schema"
    );
}

/// A listing of the past gives a folder only where a file of the moment
/// lies under it: one made since, or one that holds only files made since,
/// is not listed, and a bound folder's sub-folder of that kind is not
/// found.
#[test]
fn a_folder_made_since_the_moment_is_not_listed() {
    let (h, clock) = lab();
    h.s.file("root/labs/old/y.md", "y0");
    changed(&h, &clock);
    for folder in [
        "root/labs/fresh",
        "root/labs/empty",
        "root/apps/desk/data/fresh",
    ] {
        std::fs::create_dir_all(h.s.path.join(folder)).unwrap();
    }
    h.ok(
        "file.create",
        json!({"ref": "main:labs/fresh/z.md", "content": "z"}),
    );
    h.ok(
        "file.create",
        json!({"ref": "main:apps/desk/data/fresh/one.json", "content": "{}"}),
    );
    let (guest, _) = open_past(&h, &moment(0));
    let names = |listed: &Value| -> Vec<String> {
        listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["file"].as_str().unwrap().to_owned())
            .collect()
    };
    let labs = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "folder": "labs"}),
    )
    .unwrap();
    assert_eq!(names(&labs), ["old", "x.md"], "none made since");
    let old = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "folder": "labs", "dir": "old"}),
    )
    .unwrap();
    assert_eq!(names(&old), ["old/y.md"]);
    for dir in ["fresh", "empty"] {
        let listed = tool(
            &h,
            &guest,
            "arti_list",
            json!({"app": DESK, "folder": "labs", "dir": dir}),
        );
        assert_eq!(
            reason(&listed),
            ("not_found".to_owned(), None),
            "{dir}: {listed:?}"
        );
    }
    let all = tool(&h, &guest, "arti_list", json!({"app": DESK})).unwrap();
    let all = names(&all);
    assert!(all.contains(&"data".to_owned()), "{all:?}");
    assert!(
        !all.iter().any(|name| name.starts_with("data/fresh")),
        "{all:?}"
    );
}

/// A bound folder's sub-folder named through an in-root symlink lists as
/// the folder it resolves to was, as history names its files there; a
/// symlink in it is not listed.
#[test]
fn a_folder_named_through_a_symlink_lists_the_past_where_it_resolves() {
    let (h, clock) = lab();
    h.s.file("root/labs/real/y.md", "y0");
    std::os::unix::fs::symlink("real", h.s.path.join("root/labs/link")).unwrap();
    std::os::unix::fs::symlink("y.md", h.s.path.join("root/labs/real/alias.md")).unwrap();
    changed(&h, &clock);
    h.ok(
        "file.write",
        json!({"ref": "main:labs/real/y.md", "content": "y1", "baseRevision": revision_of("y0")}),
    );
    h.ok(
        "file.create",
        json!({"ref": "main:labs/real/new.md", "content": "n"}),
    );
    let (guest, _) = open_past(&h, &moment(0));
    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "folder": "labs", "dir": "link"}),
    )
    .unwrap();
    assert_eq!(
        listed["entries"],
        json!([{"file": "link/y.md", "kind": "file", "size": 2}]),
        "made since, and a symlink, are not listed"
    );
}

/// A folder bound in another source is held from that source's first
/// record, not the app's: before it, its files are listed as the disk
/// holds them and each read is gone.
#[test]
fn a_folder_bound_in_another_source_has_the_past_of_its_own() {
    let s = Scratch::new();
    desk(&s);
    s.file("other/labs/x.md", "x0");
    let clock = Arc::new(FakeClock::at_day(DAY));
    let d = Dispatcher::with_clock(
        Config {
            sources: vec![
                SourceConfig {
                    id: "main".into(),
                    root: s.root_path(),
                },
                SourceConfig {
                    id: "other".into(),
                    root: s.path.join("other"),
                },
            ],
            state: Some(s.path.join("state")),
            workspace: None,
        },
        clock.clone(),
    )
    .unwrap();
    let h = Harness { s, d };
    h.ok("consent.grant", json!({"ref": DESK}));
    h.ok(
        "consent.bind",
        json!({"ref": DESK, "name": "labs", "folder": "other:labs"}),
    );
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    let (guest, opened) = open_past(&h, &moment(0));
    assert_eq!(opened["past"]["reach"], moment(0), "the app's source");
    let list = |guest: &Principal| {
        tool(
            &h,
            guest,
            "arti_list",
            json!({"app": DESK, "folder": "labs"}),
        )
    };
    assert_eq!(
        reason(&list(&guest)),
        gone(),
        "never the disk of now in the place of a past not held"
    );
    let read = |guest: &Principal| {
        tool(
            &h,
            guest,
            "arti_read",
            json!({"app": DESK, "folder": "labs", "file": "x.md"}),
        )
    };
    assert_eq!(reason(&read(&guest)), gone(), "no record of its source");
    for answer in [list(&guest), read(&guest)] {
        let Err((_, data)) = answer else {
            panic!("answered")
        };
        assert!(
            !data.to_string().contains("other:"),
            "the folder by its name, never a Ref of the source it is bound in: {data}"
        );
    }
    h.ok(
        "file.write",
        json!({"ref": "other:labs/x.md", "content": "x1", "baseRevision": revision_of("x0")}),
    );
    clock.advance(MINUTE);
    assert_eq!(
        reason(&read(&open_past(&h, &moment(0)).0)),
        gone(),
        "before its first record"
    );
    assert_eq!(reason(&list(&open_past(&h, &moment(0)).0)), gone());
    let (later, _) = open_past(&h, &moment(1));
    assert_eq!(read(&later).unwrap()["content"], "x1");
    let listed = list(&later).unwrap();
    assert_eq!(
        (&listed["entries"][0]["file"], &listed["entries"][1]),
        (&json!("x.md"), &Value::Null),
        "held from its first record: {listed}"
    );
}

/// Each form a read or a listing takes reads the past: files named, in
/// the app and in a bound folder, and a listing with no glob.
#[test]
fn every_form_of_a_read_reads_the_past() {
    let (h, clock) = lab();
    changed(&h, &clock);
    let (guest, _) = open_past(&h, &moment(0));
    let named = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": DESK, "files": ["data/a.json", "data/new.json"]}),
    )
    .unwrap();
    assert_eq!(named["files"][0]["content"], json!({"n": 0}));
    assert_eq!(named["files"][1]["error"], "not_found", "made since");
    let bound = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": DESK, "folder": "labs", "files": ["x.md"]}),
    )
    .unwrap();
    assert_eq!(bound["files"][0]["content"], "x0");
    assert_eq!(bound["files"][0]["revision"], revision_of("x0"));
    let all = tool(&h, &guest, "arti_list", json!({"app": DESK})).unwrap();
    let entries: Vec<&str> = all["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["file"].as_str().unwrap())
        .collect();
    assert!(entries.contains(&"data/b.md"), "removed since: {entries:?}");
    assert!(
        !entries.contains(&"data/new.json"),
        "made since: {entries:?}"
    );
    let page = all["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["file"] == "app.html")
        .unwrap();
    assert_eq!(page["size"], PAGE_V1.len(), "the page as it was");
}

/// Every channel that writes, records, opens, or reaches out is closed to a
/// guest of the past, each with `forbidden`, `detail: "past"`.
#[test]
fn every_outward_channel_of_a_guest_of_the_past_is_closed() {
    let (h, clock) = lab();
    changed(&h, &clock);
    let (guest, _) = open_past(&h, &moment(0));
    let tools = [
        (
            "arti_save",
            json!({"app": DESK, "file": "data/a.json", "data": {"n": 9}, "baseRevision": revision_of("{\"n\":1}")}),
        ),
        (
            "arti_save",
            json!({"app": DESK, "file": "data/outbox/answer.json", "data": {"id": "x"}}),
        ),
        (
            "arti_save",
            json!({"app": DESK, "file": "data/storage/theme.txt", "text": "dark"}),
        ),
        (
            "arti_delete",
            json!({"app": DESK, "file": "data/a.json", "baseRevision": revision_of("{\"n\":1}")}),
        ),
        ("arti_open", json!({"app": DESK, "file": "data/a.json"})),
        ("arti_open", json!({"app": DESK, "ref": "main:labs/x.md"})),
        ("arti_waiting", json!({"app": DESK})),
        (
            "arti_log",
            json!({"app": DESK, "level": "error", "message": "m"}),
        ),
        ("arti_update_app", json!({"app": DESK})),
        ("arti_inspect", json!({"ref": DESK})),
        ("arti_check", json!({"ref": DESK})),
    ];
    for (name, arguments) in tools {
        assert_eq!(
            reason(&tool(&h, &guest, name, arguments.clone())),
            past(),
            "{name} {arguments}"
        );
    }
    let methods = [
        (
            "file.write",
            json!({"ref": A, "content": "{}", "baseRevision": revision_of("{\"n\":1}")}),
        ),
        (
            "file.create",
            json!({"ref": "main:apps/desk/data/c.json", "content": "{}"}),
        ),
        (
            "file.delete",
            json!({"ref": A, "baseRevision": revision_of("{\"n\":1}")}),
        ),
        ("file.read", json!({"ref": A})),
        ("watch.subscribe", json!({"dir": DESK})),
        ("watch.subscribe", json!({"refs": [A]})),
        (
            "diagnostics.report",
            json!({"level": "error", "message": "m"}),
        ),
        ("catalog.list", json!({"ref": DESK})),
        ("artifact.inspect", json!({"ref": DESK})),
    ];
    for (method, params) in methods {
        assert_eq!(
            reason(&h.as_(&guest, method, params.clone())),
            past(),
            "{method} {params}"
        );
    }
    assert!(h.as_(&guest, "core.hello", json!({})).is_ok());
    assert!(h.as_(&guest, "core.contract", json!({})).is_ok());
    assert!(
        h.as_(
            &guest,
            "watch.unsubscribe",
            json!({"subscription": "w-none"})
        )
        .is_ok(),
        "letting a watch go reaches nothing"
    );
    let instance = guest.id.clone();
    assert_eq!(
        reason(&h.as_(
            &Principal::shell(),
            "guest.folder",
            json!({"instance": instance, "folder": "labs", "file": "x.md"}),
        )),
        past(),
        "the shell opens nothing for it"
    );
    assert_eq!(h.s.text("root/apps/desk/data/a.json").unwrap(), "{\"n\":1}");
    assert!(!h.s.exists("root/apps/desk/data/outbox"));
    assert!(!h.s.exists("root/apps/desk/data/storage"));
    let (now, _) = open_guest(&h, DESK);
    assert!(
        tool(
            &h,
            &now,
            "arti_read",
            json!({"app": DESK, "file": "data/a.json"})
        )
        .is_ok(),
        "a guest of now is not held to it"
    );
}

#[test]
fn a_moment_is_a_time_already_passed() {
    let (h, clock) = lab();
    changed(&h, &clock);
    // The clock stands at the start of minute 2: its second has not ended.
    for at in ["yesterday", "1969-12-31T23:59:59Z", &moment(3), &moment(2)] {
        let (why, data) = h.fails("guest.open", json!({"ref": DESK, "at": at}));
        assert_eq!(
            (why.as_str(), &data["pointer"]),
            ("invalid_params", &json!("/at")),
            "{at}"
        );
        let (why, _) = h.fails("app.state", json!({"ref": DESK, "at": at}));
        assert_eq!(why, "invalid_params", "{at}");
    }
    clock.advance(Duration::from_secs(1));
    assert!(
        h.as_(
            &Principal::shell(),
            "guest.open",
            json!({"ref": DESK, "at": moment(2)})
        )
        .is_ok(),
        "once its second has ended"
    );
    let (none, none_clock) = lab_with(None);
    none_clock.advance(MINUTE);
    let (why, _) = none.fails("guest.open", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(
        why, "unsupported",
        "a core that keeps no history reads no past"
    );
    let (why, _) = none.fails("app.state", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(why, "unsupported");
}

/// What history no longer holds is never guessed: each read refused is
/// refused alone, and a moment before the source's reach opens nothing.
#[test]
fn what_history_no_longer_holds_is_gone_for_that_read_alone() {
    let (mut h, clock) = lab();
    h.keep_history(|history| history.with_counts(2, 1000));
    changed(&h, &clock);
    for n in 2..=4 {
        clock.advance(MINUTE);
        h.ok(
            "file.write",
            json!({"ref": A, "content": format!("{{\"n\":{n}}}"), "baseRevision": revision_of(&format!("{{\"n\":{}}}", n - 1))}),
        );
    }
    let pruned = h.d.history.as_ref().unwrap().prune(&Ctx::background());
    assert!(
        matches!(pruned, Ok(crate::history::Pruned::Done { .. })),
        "{pruned:?}"
    );
    let (guest, opened) = open_past(&h, &moment(0));
    assert_eq!(
        opened["past"],
        json!({"at": moment(0), "reach": moment(0)}),
        "the source is held from its first record"
    );
    let read = |file: &str| tool(&h, &guest, "arti_read", json!({"app": DESK, "file": file}));
    assert_eq!(
        reason(&read("data/a.json")),
        gone(),
        "its own records were cut"
    );
    assert_eq!(
        read("data/b.md").unwrap()["content"],
        "b0",
        "the rest is read"
    );
    let many = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": DESK, "files": ["data/a.json", "data/b.md"]}),
    )
    .unwrap();
    assert_eq!(
        many["files"][0],
        json!({"file": "data/a.json", "error": "not_found", "detail": "gone"})
    );
    assert_eq!(many["files"][1]["content"], "b0");
    let listed = tool(
        &h,
        &guest,
        "arti_list",
        json!({"app": DESK, "glob": "data/a.json"}),
    )
    .unwrap();
    assert_eq!(
        listed["entries"],
        json!([{"file": "data/a.json", "kind": "file"}]),
        "listed as the disk holds it, without what history cannot say"
    );
    let state = h.ok("app.state", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(
        state["files"][0],
        json!({"file": "data/a.json", "state": "unreadable", "writable": false})
    );

    // Age takes every record: the source's past before them is gone.
    h.keep_history(|history| history.with_limits(u64::MAX, Duration::from_secs(60)));
    clock.advance(MINUTE * 10);
    let pruned = h.d.history.as_ref().unwrap().prune(&Ctx::background());
    assert!(
        matches!(pruned, Ok(crate::history::Pruned::Done { .. })),
        "{pruned:?}"
    );
    let (why, data) = h.fails("guest.open", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(
        (why.as_str(), data["detail"].as_str()),
        ("not_found", Some("gone"))
    );
    let (why, data) = h.fails("app.state", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(
        (why.as_str(), data["detail"].as_str()),
        ("not_found", Some("gone"))
    );
    let (_, opened) = open_past(&h, &moment(6));
    let reach = opened["past"]["reach"].as_str().expect("a reach");
    assert!(
        reach > moment(0).as_str() && reach <= moment(6).as_str(),
        "{reach}"
    );
    assert_eq!(
        reason(&tool(
            &h,
            &guest,
            "arti_read",
            json!({"app": DESK, "file": "data/b.md"})
        )),
        gone(),
        "an instance already open is refused each read alike"
    );
    for args in [
        json!({"app": DESK}),
        json!({"app": DESK, "folder": "labs"}),
        json!({"app": DESK, "glob": "data/*"}),
    ] {
        assert_eq!(
            reason(&tool(&h, &guest, "arti_list", args.clone())),
            gone(),
            "and each listing, whole: {args}"
        );
    }
    assert_eq!(
        reason(&tool(
            &h,
            &guest,
            "arti_read_many",
            json!({"app": DESK, "glob": "data/*"})
        )),
        gone()
    );
}

/// A folder whose writes cannot be waited for, its lock failing as one a
/// write may hold, says nothing of its past: each file read there is
/// `gone`, and a listing that walks it is `gone` whole. A volume that takes
/// no lock holds no write to wait for.
#[test]
fn a_folder_whose_writes_cannot_be_waited_for_says_nothing_of_its_past() {
    let (h, clock) = lab();
    changed(&h, &clock);
    let (guest, _) = open_past(&h, &moment(0));
    let read = || {
        tool(
            &h,
            &guest,
            "arti_read",
            json!({"app": DESK, "file": "data/a.json"}),
        )
    };
    crate::store::LOCK_FAILS.set(Some(FsError::Io(std::io::ErrorKind::Other)));
    assert_eq!(reason(&read()), gone(), "a read");
    crate::store::LOCK_FAILS.set(Some(FsError::Io(std::io::ErrorKind::Other)));
    let many = tool(
        &h,
        &guest,
        "arti_read_many",
        json!({"app": DESK, "files": ["data/a.json", "app.html"]}),
    )
    .unwrap();
    assert_eq!(
        many["files"][0],
        json!({"file": "data/a.json", "error": "not_found", "detail": "gone"}),
        "its folder's file"
    );
    assert_eq!(many["files"][1]["content"], PAGE_V1, "another folder's");
    crate::store::LOCK_FAILS.set(Some(FsError::Io(std::io::ErrorKind::Other)));
    assert_eq!(
        reason(&tool(&h, &guest, "arti_list", json!({"app": DESK}))),
        gone(),
        "a listing"
    );
    crate::store::LOCK_FAILS.set(Some(FsError::Io(std::io::ErrorKind::Unsupported)));
    assert_eq!(
        read().unwrap()["content"],
        json!({"n": 0}),
        "a volume without locks"
    );
}

/// The page's store is composed with its key files as they were, and
/// saves nothing (decision 55).
#[test]
fn the_store_of_a_guest_of_the_past_holds_its_keys_as_they_were() {
    let (h, clock) = lab();
    h.s.file(
        "root/apps/desk/app.html",
        "<script>localStorage.getItem('theme')</script>",
    );
    h.s.file("root/apps/desk/data/storage/theme.txt", "dark");
    h.s.file("root/apps/desk/data/storage/old.txt", "kept");
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    let theme = "main:apps/desk/data/storage/theme.txt";
    h.ok(
        "file.write",
        json!({"ref": theme, "content": "light", "baseRevision": revision_of("dark")}),
    );
    h.ok(
        "file.create",
        json!({"ref": "main:apps/desk/data/storage/new.txt", "content": "fresh"}),
    );
    h.ok(
        "file.delete",
        json!({"ref": "main:apps/desk/data/storage/old.txt", "baseRevision": revision_of("kept")}),
    );
    clock.advance(MINUTE);
    let (_, opened) = open_past(&h, &moment(0));
    let html = opened["entry"]["html"].as_str().unwrap();
    let start = html.find("({\"files\":").expect("the layer") + 1;
    let end = start + html[start..].find(");</script>").unwrap();
    let config: Value = serde_json::from_str(&html[start..end]).unwrap();
    let files: Vec<(&str, &str)> = config["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["file"].as_str().unwrap(), f["text"].as_str().unwrap()))
        .collect();
    assert_eq!(
        files,
        [
            ("data/storage/old.txt", "kept"),
            ("data/storage/theme.txt", "dark")
        ]
    );
    assert_eq!(
        (&config["read"], &config["truncated"]),
        (&json!(true), &json!(false))
    );
    let state = h.ok("app.state", json!({"ref": DESK, "at": moment(0)}));
    assert_eq!(state["writable"], false, "the store saves nothing");
}

/// A device reads the past where it may read now, under the contract it
/// holds: of what the Mac's window gave the app, the folder bound to it
/// that the device reads, and nothing more.
#[test]
fn a_device_reads_the_past_where_it_may_read_now() {
    let (h, clock) = lab();
    changed(&h, &clock);
    const SECRET: &str = "00000000000000000000000000000000000000000000000000000000000000b2";
    let record = json!({"version": 1, "on": true, "port": 7790, "devices": [{
        "id": "d-00000000000000b2", "name": "Test phone",
        "secret": crate::rpc::secret_digest(SECRET),
        "apps": [DESK], "documents": false
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let settings = h.d.device_settings(&Ctx::background());
    let device =
        h.d.mint_device(&Ctx::background(), settings.authenticate(SECRET).unwrap());
    let opened = h
        .as_(&device, "guest.open", json!({"ref": DESK, "at": moment(0)}))
        .unwrap();
    assert_eq!(opened["past"]["at"], moment(0));
    assert_eq!(opened["contract"]["folders"][0]["consent"], "granted");
    assert_eq!(opened["contract"]["data"]["writable"], false);
    let guest = Principal::guest(opened["instance"].as_str().unwrap());
    assert_eq!(
        tool(
            &h,
            &guest,
            "arti_read",
            json!({"app": DESK, "file": "data/a.json"})
        )
        .unwrap()["content"],
        json!({"n": 0})
    );
    assert_eq!(
        reason(&tool(
            &h,
            &guest,
            "arti_save",
            json!({"app": DESK, "file": "data/a.json", "data": {}, "baseRevision": revision_of("{\"n\":1}")}),
        )),
        past()
    );
    let state = h
        .as_(&device, "app.state", json!({"ref": DESK, "at": moment(0)}))
        .unwrap();
    assert_eq!(state["files"][0]["revision"], revision_of("{\"n\":0}"));
    assert_eq!(state["folders"], json!([{"name": "labs", "granted": true}]));
}

/// A device opens no past of an app in a source the user did not give it,
/// as it opens no present there.
#[test]
fn a_device_opens_no_past_where_it_may_not_read_now() {
    let s = Scratch::new();
    desk(&s);
    s.file("other/apps/desk/app.html", PAGE_V1);
    s.file("other/apps/desk/data/a.json", "{\"n\":0}");
    let clock = Arc::new(FakeClock::at_day(DAY));
    let d = Dispatcher::with_clock(
        Config {
            sources: vec![
                SourceConfig {
                    id: "main".into(),
                    root: s.root_path(),
                },
                SourceConfig {
                    id: "other".into(),
                    root: s.path.join("other"),
                },
            ],
            state: Some(s.path.join("state")),
            workspace: None,
        },
        clock.clone(),
    )
    .unwrap();
    let h = Harness { s, d };
    // History's first record of each source, at the clock's start.
    h.ok("guest.open", json!({"ref": DESK}));
    h.ok("guest.open", json!({"ref": "other:apps/desk"}));
    clock.advance(MINUTE);
    const SECRET: &str = "00000000000000000000000000000000000000000000000000000000000000b3";
    let record = json!({"version": 1, "on": true, "port": 7790, "devices": [{
        "id": "d-00000000000000b3", "name": "Test phone",
        "secret": crate::rpc::secret_digest(SECRET),
        "apps": [DESK], "documents": false
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let settings = h.d.device_settings(&Ctx::background());
    let device =
        h.d.mint_device(&Ctx::background(), settings.authenticate(SECRET).unwrap());
    for (method, params) in [
        (
            "guest.open",
            json!({"ref": "other:apps/desk", "at": moment(0)}),
        ),
        (
            "app.state",
            json!({"ref": "other:apps/desk", "at": moment(0)}),
        ),
        ("guest.open", json!({"ref": "other:apps/desk"})),
    ] {
        let (why, data) = h.as_(&device, method, params.clone()).unwrap_err();
        assert_eq!(
            (why.as_str(), data["detail"].as_str()),
            ("forbidden", Some("not_granted")),
            "{method} {params}"
        );
    }
    h.as_(&device, "guest.open", json!({"ref": DESK, "at": moment(0)}))
        .unwrap();
}

/// A lone page opens as artidir saw it last at or before the moment,
/// whether or not a record follows the moment.
#[test]
fn a_lone_page_of_the_past_is_the_page_artidir_saw() {
    let (h, clock) = lab();
    h.s.file("root/notes/page.html", "<p>one</p>");
    h.ok("guest.open", json!({"ref": "main:notes/page.html"}));
    clock.advance(MINUTE);
    h.s.file("root/notes/page.html", "<p>two</p>");
    clock.advance(MINUTE);
    let page = |h: &Harness| {
        let opened = h.ok(
            "guest.open",
            json!({"ref": "main:notes/page.html", "at": moment(0)}),
        );
        assert_eq!(opened["contract"]["kind"], "file");
        opened["entry"]["html"].as_str().unwrap().to_owned()
    };
    assert!(
        page(&h).contains("<p>one</p>"),
        "changed past the core, and not seen since: the page artidir saw"
    );
    h.ok("guest.open", json!({"ref": "main:notes/page.html"}));
    clock.advance(MINUTE);
    assert!(page(&h).contains("<p>one</p>"), "as it was seen then");
}

/// A read of many files of the past stops at the budget by the bytes it
/// returns, from the disk or from history, not only the disk's: files
/// small now that were large at the moment, all on one kept copy, read
/// a page at a time, each file once.
#[test]
fn a_read_of_many_files_of_the_past_stops_at_the_bytes_it_returns() {
    let (h, clock) = lab();
    let large = "a".repeat(5 * 1024 * 1024);
    let names = ["data/p0.md", "data/p1.md", "data/p2.md", "data/p3.md"];
    for name in names {
        h.s.file(&format!("root/apps/desk/{name}"), &large);
    }
    open_guest(&h, DESK);
    clock.advance(MINUTE);
    for name in names {
        h.ok(
            "file.write",
            json!({"ref": format!("{DESK}/{name}"), "content": "now", "baseRevision": revision_of(&large)}),
        );
    }
    clock.advance(MINUTE);
    let (guest, _) = open_past(&h, &moment(0));
    let mut cursor: Option<String> = None;
    let mut read = Vec::new();
    loop {
        let mut args = json!({"app": DESK, "glob": "data/p*.md"});
        if let Some(cursor) = &cursor {
            args["cursor"] = json!(cursor);
        }
        super::super::past::KEPT_READS.set(0);
        let page = tool(&h, &guest, "arti_read_many", args).unwrap();
        let kept = super::super::past::KEPT_READS.get();
        let files = page["files"].as_array().unwrap();
        assert!(kept <= 2, "kept bytes read past the budget: {kept}");
        for file in files {
            assert_eq!(file["content"].as_str().map(str::len), Some(large.len()));
            read.push(file["file"].as_str().unwrap().to_owned());
        }
        cursor = page["cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(read, names, "each file once, in order");
}
