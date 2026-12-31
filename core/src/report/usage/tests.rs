//! `artidir usage` over real folders (`spec/cli.md` §2.3): machine state
//! as artidir leaves it, with each record's time and each day written
//! out, so nothing depends on the real clock or on the order the system
//! lists entries in.

use super::{monday, usage};
use crate::rpc::parse_rfc3339;
use crate::testing::{Scratch, ctx, departures, tree};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime};

/// The time `text`, an RFC 3339 time, names.
fn at(text: &str) -> SystemTime {
    let seconds = u64::try_from(parse_rfc3339(text).unwrap()).unwrap();
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

/// Machine state with a workspace at `root/` and a mounted folder `books`.
fn sources(s: &Scratch) {
    let root = |rel: &str| s.path.join(rel).to_string_lossy().into_owned();
    s.dir("books");
    s.file(
        "state/sources.json",
        &json!({
            "version": 1,
            "main": root("root"),
            "sources": [{ "id": "books", "root": root("books") }]
        })
        .to_string(),
    );
}

/// An activity record as history stores one, made at `when` under the
/// source root at `root`.
struct Record<'a> {
    when: &'a str,
    root: &'a str,
    target: &'a str,
    op: &'a str,
    principal: &'a str,
    by: Option<&'a str>,
}

fn record(s: &Scratch, number: usize, record: &Record<'_>) {
    let ms = u64::try_from(parse_rfc3339(record.when).unwrap()).unwrap() * 1000;
    let mut value = json!({
        "version": 1,
        "at": ms,
        "root": s.path.join(record.root).to_string_lossy(),
        "ref": record.target,
        "op": record.op,
        "principal": record.principal,
    });
    if let Some(by) = record.by {
        value["by"] = json!(by);
    }
    s.file(
        &format!("state/history/activity/{ms:016}-{number:016x}.json"),
        &value.to_string(),
    );
}

/// A change at `when` in the workspace.
fn wrote<'a>(
    when: &'a str,
    target: &'a str,
    principal: &'a str,
    by: Option<&'a str>,
) -> Record<'a> {
    Record {
        when,
        root: "root",
        target,
        op: "write",
        principal,
        by,
    }
}

/// A machine a lab's agent writes to, a tracker the user writes in and
/// shows most days, and a chat that made an app nobody opened.
fn used(s: &Scratch) {
    sources(s);
    s.file(
        "state/state.json",
        &json!({
            "version": 1,
            "days": [
                { "day": "2026-11-12", "used": ["main:apps/track", "books:."] },
                { "day": "2026-11-11", "used": ["main:apps/track"] },
                { "day": "2026-11-10", "used": ["main:apps/track"] },
                { "day": "2026-11-09", "used": ["main:apps/track"] },
                { "day": "2026-11-05", "used": ["main:apps/lab"] },
                { "day": "2026-10-01", "used": ["main:apps/track"] }
            ]
        })
        .to_string(),
    );
    let lab = "main:apps/lab/data/status.json";
    let records = [
        wrote("2026-11-10T01:00:00Z", lab, "cli", Some("lab-agent")),
        wrote("2026-11-11T01:00:00Z", lab, "cli", Some("lab-agent")),
        wrote("2026-11-12T01:00:00Z", lab, "cli", Some("lab-agent")),
        wrote(
            "2026-11-01T08:00:00Z",
            "main:apps/lab/data/runs/1.json",
            "cli",
            None,
        ),
        wrote(
            "2026-11-09T04:00:00Z",
            "main:apps/track/data/notes.json",
            "guest",
            None,
        ),
        wrote(
            "2026-11-12T04:30:00Z",
            "main:apps/track/data/notes.json",
            "guest",
            None,
        ),
        wrote("2026-10-20T10:00:00Z", "main:notes/a.md", "shell", None),
        // Above no `data/`, in an app known by its days of use.
        Record {
            op: "restore",
            ..wrote(
                "2026-11-09T05:00:00Z",
                "main:apps/track/app.html",
                "shell",
                None,
            )
        },
        // An app known only by what a chat wrote in it, and then its code.
        Record {
            op: "create",
            ..wrote(
                "2026-11-03T12:00:00Z",
                "main:apps/chat/data/x.json",
                "mcp",
                Some("Claude"),
            )
        },
        wrote(
            "2026-11-03T12:05:00Z",
            "main:apps/chat/app.html",
            "mcp",
            Some("Claude"),
        ),
        // `data` at the top of a source is no app's.
        wrote("2026-11-02T00:00:00Z", "main:data/top.json", "shell", None),
        // What is not a change, not under the source's root now, or in a
        // source this machine no longer has, is not counted.
        Record {
            op: "seen",
            ..wrote(
                "2026-11-12T09:00:00Z",
                "main:apps/track/app.html",
                "shell",
                None,
            )
        },
        Record {
            root: "moved",
            ..wrote("2026-09-01T00:00:00Z", lab, "cli", Some("lab-agent"))
        },
        wrote(
            "2026-11-12T10:00:00Z",
            "gone:apps/x/data/y.json",
            "cli",
            None,
        ),
    ];
    for (number, each) in records.iter().enumerate() {
        record(s, number, each);
    }
    s.file("state/history/activity/not-a-record.json", "{");
}

#[test]
fn changes_count_by_place_and_writer_and_days_by_week() {
    let s = Scratch::new();
    used(&s);
    let before = tree(&s.path);
    let report = usage(
        &ctx(),
        &s.path.join("state"),
        &s.path.join("default"),
        at("2026-11-13T02:00:00Z"),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        json!({
            "reportVersion": 1,
            "tool": { "name": "artidir", "version": env!("CARGO_PKG_VERSION") },
            "from": "2026-10-20T10:00:00Z",
            "to": "2026-11-13T02:00:00Z",
            "writes": { "shell": 3, "guest": 2, "cli": 4, "mcp": 2, "device": 0 },
            "weeks": [
                { "from": "2026-11-09",
                  "used": [{ "ref": "main:apps/track", "count": 4 }, { "ref": "books:.", "count": 1 }],
                  "daily": ["main:apps/track"] },
                { "from": "2026-11-02",
                  "used": [{ "ref": "main:apps/lab", "count": 1 }],
                  "daily": [] },
                { "from": "2026-10-26", "used": [], "daily": [] },
                { "from": "2026-10-19", "used": [], "daily": [] },
                { "from": "2026-10-12", "used": [], "daily": [] }
            ],
            "places": [
                { "ref": "books:.", "days": ["2026-11-12"], "writes": 0, "writers": [] },
                { "ref": "main:.", "days": [], "writes": 2, "last": "2026-11-02T00:00:00Z",
                  "writers": [{ "principal": "shell", "writes": 2, "last": "2026-11-02T00:00:00Z" }] },
                { "ref": "main:apps/chat", "days": [], "writes": 2, "last": "2026-11-03T12:05:00Z",
                  "writers": [{ "principal": "mcp", "by": "Claude", "writes": 2, "last": "2026-11-03T12:05:00Z" }] },
                { "ref": "main:apps/lab", "days": ["2026-11-05"], "writes": 4, "last": "2026-11-12T01:00:00Z",
                  "writers": [
                      { "principal": "cli", "by": "lab-agent", "writes": 3, "last": "2026-11-12T01:00:00Z" },
                      { "principal": "cli", "writes": 1, "last": "2026-11-01T08:00:00Z" }
                  ] },
                { "ref": "main:apps/track",
                  "days": ["2026-11-12", "2026-11-11", "2026-11-10", "2026-11-09", "2026-10-01"],
                  "writes": 3, "last": "2026-11-12T04:30:00Z",
                  "writers": [
                      { "principal": "guest", "writes": 2, "last": "2026-11-12T04:30:00Z" },
                      { "principal": "shell", "writes": 1, "last": "2026-11-09T05:00:00Z" }
                  ] }
            ]
        })
    );
    assert_eq!(tree(&s.path), before, "read-only");
}

#[test]
fn names_of_one_key_are_one_writer_shown_as_the_newest_kept_it() {
    let s = Scratch::new();
    sources(&s);
    let (lab, track) = (
        "main:apps/lab/data/status.json",
        "main:apps/track/data/days.json",
    );
    let (watch, watch_emoji) = ("Watch \u{231a}", "Watch \u{231a}\u{fe0f}");
    let records = [
        // As a core whose rule kept no selector kept the name.
        wrote(
            "2026-11-10T01:00:00Z",
            lab,
            "device",
            Some("Kitchen \u{2764} phone"),
        ),
        wrote(
            "2026-11-11T01:00:00Z",
            lab,
            "device",
            Some("Kitchen \u{2764}\u{fe0f} phone"),
        ),
        wrote(
            "2026-11-09T01:00:00Z",
            lab,
            "device",
            Some("Kitchen \u{2764} phone"),
        ),
        // Two at one moment, read in either order: the greater name is
        // shown.
        wrote("2026-11-12T01:00:00Z", lab, "cli", Some(watch_emoji)),
        wrote("2026-11-12T01:00:00Z", lab, "cli", Some(watch)),
        wrote("2026-11-12T01:00:00Z", track, "cli", Some(watch)),
        wrote("2026-11-12T01:00:00Z", track, "cli", Some(watch_emoji)),
    ];
    for (number, record) in records.iter().enumerate() {
        super::tests::record(&s, number, record);
    }
    let report = usage(
        &ctx(),
        &s.path.join("state"),
        &s.path.join("default"),
        at("2026-11-13T02:00:00Z"),
    )
    .unwrap();
    let places = serde_json::to_value(&report).unwrap()["places"].clone();
    let watched = json!({ "principal": "cli", "by": watch_emoji, "writes": 2, "last": "2026-11-12T01:00:00Z" });
    assert_eq!(
        places[0]["writers"],
        json!([
            { "principal": "device", "by": "Kitchen \u{2764}\u{fe0f} phone", "writes": 3, "last": "2026-11-11T01:00:00Z" },
            watched
        ]),
        "{places}"
    );
    assert_eq!(places[1]["writers"], json!([watched]), "{places}");
}

#[test]
fn a_week_starts_on_monday() {
    // 2026-11-09 was a Monday: day 20,766 since 1970-01-01, a Thursday.
    assert_eq!(monday(20_766), 20_766);
    assert_eq!(monday(20_772), 20_766, "its Sunday");
    assert_eq!(monday(20_773), 20_773, "the next Monday");
    assert_eq!(monday(0), -3, "the Monday before the first Thursday");
}

#[test]
fn a_day_the_calendar_is_ahead_of_utc_by_leads_the_weeks() {
    let s = Scratch::new();
    sources(&s);
    s.file(
        "state/state.json",
        &json!({ "version": 1, "days": [{ "day": "2026-11-16", "used": ["main:apps/track"] }] })
            .to_string(),
    );
    // Sunday evening in UTC is already Monday where the user is.
    let report = usage(
        &ctx(),
        &s.path.join("state"),
        &s.path.join("default"),
        at("2026-11-15T20:00:00Z"),
    )
    .unwrap();
    let weeks: Vec<&str> = report.weeks.iter().map(|w| w.from.as_str()).collect();
    assert_eq!(
        weeks,
        [
            "2026-11-16",
            "2026-11-09",
            "2026-11-02",
            "2026-10-26",
            "2026-10-19"
        ]
    );
    assert_eq!(report.weeks[0].used.len(), 1);
}

#[test]
fn weeks_go_on_after_the_last_day_of_use() {
    let s = Scratch::new();
    sources(&s);
    s.file(
        "state/state.json",
        &json!({ "version": 1, "days": [{ "day": "2026-10-01", "used": ["main:apps/track"] }] })
            .to_string(),
    );
    let report = usage(
        &ctx(),
        &s.path.join("state"),
        &s.path.join("default"),
        at("2026-11-13T02:00:00Z"),
    )
    .unwrap();
    assert_eq!(report.weeks[0].from, "2026-11-09", "the week of the report");
    assert!(
        report.weeks.iter().all(|w| w.used.is_empty()),
        "a day older than the five weeks is in none of them"
    );
    assert_eq!(report.places[0].days, ["2026-10-01"]);
}

#[test]
fn without_machine_state_the_report_is_empty_and_nothing_is_made() {
    let s = Scratch::new();
    let before = tree(&s.path);
    let now = at("2026-11-13T02:00:00Z");
    let none = usage(&ctx(), &s.path.join("state"), &s.path.join("default"), now).unwrap();
    assert_eq!(
        serde_json::to_value(&none).unwrap(),
        json!({
            "reportVersion": 1,
            "tool": { "name": "artidir", "version": env!("CARGO_PKG_VERSION") },
            "to": "2026-11-13T02:00:00Z",
            "writes": { "shell": 0, "guest": 0, "cli": 0, "mcp": 0, "device": 0 },
            "weeks": [],
            "places": []
        })
    );
    assert_eq!(tree(&s.path), before, "no folder is made");

    // Machine state with no history yet, and a state file that is not one.
    s.file("state/state.json", "not json");
    let before = tree(&s.path);
    let empty = usage(&ctx(), &s.path.join("state"), &s.path.join("default"), now).unwrap();
    assert!(empty.places.is_empty() && empty.weeks.is_empty());
    assert_eq!(tree(&s.path), before, "read-only");
}

#[test]
fn the_report_is_what_its_schema_says() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../spec/schemas/usage.v1.schema.json"
    ))
    .unwrap();
    let s = Scratch::new();
    used(&s);
    let now = at("2026-11-13T02:00:00Z");
    let full = usage(&ctx(), &s.path.join("state"), &s.path.join("default"), now).unwrap();
    let fresh = Scratch::new();
    let empty = usage(
        &ctx(),
        &fresh.path.join("state"),
        &fresh.path.join("default"),
        now,
    )
    .unwrap();
    for report in [full, empty] {
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(
            departures(&schema["$defs"], &schema, &value, ""),
            Vec::<String>::new()
        );
    }
}
