//! `artidir usage` end to end (`spec/cli.md` §2.3), with its reports pinned
//! by goldens in `hosts/cli/testdata/golden/`. Machine state is written out
//! as artidir leaves it, each record with its time, and the report is made
//! as of a given time, so nothing depends on the real clock.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use serde_json::{Value, json};
use std::process::{Command, Output};

mod common;

use common::{Scratch, text};

/// The time every report here is made at: a Friday.
const NOW: &str = "2026-11-13T02:00:00Z";

impl Scratch {
    fn usage(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_artidir"))
            .arg("usage")
            .args(args)
            .env("ARTIDIR_STATE_DIR", self.0.join("state"))
            .env("ARTIDIR_WORKSPACE", self.0.join("ws"))
            .output()
            .unwrap()
    }

    /// An activity record as history stores one: a change at `second` of
    /// 2026-11-12, in the workspace.
    fn record(&self, second: u64, target: &str, principal: &str, by: Option<&str>) {
        // 2026-11-12T00:00:00Z, in milliseconds.
        let ms = (20_769 * 86_400 + second) * 1000;
        let mut value = json!({
            "version": 1,
            "at": ms,
            "root": self.0.join("ws").to_string_lossy(),
            "ref": target,
            "op": "write",
            "principal": principal,
        });
        if let Some(by) = by {
            value["by"] = json!(by);
        }
        self.file(
            &format!("state/history/activity/{ms:016}-{second:016x}.json"),
            &value.to_string(),
        );
    }
}

fn golden(name: &str, value: &str) {
    insta::with_settings!({
        snapshot_path => "../testdata/golden",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(name, value);
    });
}

#[test]
fn usage_reports_the_days_of_use_by_week_and_who_wrote_where() {
    let s = Scratch::empty("usage");
    s.file("books/b.md", "b");
    let root = |rel: &str| s.0.join(rel).to_string_lossy().into_owned();
    s.file(
        "state/sources.json",
        &json!({
            "version": 1,
            "main": root("ws"),
            "sources": [{ "id": "books", "root": root("books") }]
        })
        .to_string(),
    );
    s.file(
        "state/state.json",
        &json!({
            "version": 1,
            "days": [
                { "day": "2026-11-12", "used": ["main:apps/track", "books:."] },
                { "day": "2026-11-11", "used": ["main:apps/track"] },
                { "day": "2026-11-10", "used": ["main:apps/track"] },
                { "day": "2026-11-09", "used": ["main:apps/track"] },
                { "day": "2026-11-05", "used": ["main:apps/lab"] }
            ]
        })
        .to_string(),
    );
    s.record(
        60,
        "main:apps/lab/data/status.json",
        "cli",
        Some("lab-agent"),
    );
    s.record(
        120,
        "main:apps/lab/data/status.json",
        "cli",
        Some("lab-agent"),
    );
    s.record(180, "main:apps/lab/data/runs/1.json", "cli", None);
    s.record(240, "main:apps/track/data/notes.json", "guest", None);
    s.record(300, "main:notes/a.md", "shell", None);
    // A name is whatever its writer declared: one that would move the
    // text is counted without what moves it, as history reads it.
    s.record(
        360,
        "main:apps/lab/data/status.json",
        "cli",
        Some("lab\u{202e}tnega"),
    );

    let before = s.tree();
    let json = s.usage(&["--json", "--now", NOW]);
    let human = s.usage(&["--now", NOW]);
    assert_eq!(s.tree(), before, "usage writes nothing");
    assert_eq!(json.status.code(), Some(0), "{}", text(&json.stderr));
    assert_eq!(human.status.code(), Some(0), "{}", text(&human.stderr));
    for out in [&json.stdout, &human.stdout] {
        assert!(
            !text(out).contains(&s.0.display().to_string()),
            "path-free: {}",
            text(out)
        );
    }
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(report["reportVersion"], 1);
    assert_eq!(report["weeks"][0]["daily"], json!(["main:apps/track"]));
    golden(
        "usage.json",
        &text(&json.stdout).replace(env!("CARGO_PKG_VERSION"), "VERSION"),
    );
    golden("usage.txt", &text(&human.stdout));
}

#[test]
fn usage_counts_a_real_put_under_its_app_and_its_writer() {
    let s = Scratch::workspace();
    let put = s.artidir(
        &[
            "put",
            "main:apps/w/data/today.md",
            "--create",
            "--by",
            "lab-agent",
        ],
        "x",
    );
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    let out = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["usage", "--json"])
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["writes"],
        json!({ "shell": 0, "guest": 0, "cli": 1, "mcp": 0, "device": 0 })
    );
    let place = &report["places"][0];
    assert_eq!(place["ref"], "main:apps/w");
    assert_eq!(place["writes"], 1);
    assert_eq!(place["writers"][0]["principal"], "cli");
    assert_eq!(place["writers"][0]["by"], "lab-agent");
    assert_eq!(report["weeks"], json!([]), "no day of use is recorded");
}

#[test]
fn usage_without_machine_state_is_empty_and_makes_none() {
    let s = Scratch::empty("usage-fresh");
    let json = s.usage(&["--json", "--now", NOW]);
    let human = s.usage(&["--now", NOW]);
    assert_eq!(json.status.code(), Some(0), "{}", text(&json.stderr));
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(report["places"], json!([]));
    assert_eq!(report.get("from"), None);
    assert_eq!(
        text(&human.stdout),
        "writes kept: none\ndays of use: none recorded yet; the desktop app records a day when it shows an app or a file\n"
    );
    assert!(s.tree().is_empty(), "no folder is made");

    let wrong = s.usage(&["--now", "yesterday"]);
    assert_eq!(wrong.status.code(), Some(2), "a usage error");
    assert!(text(&wrong.stderr).contains("--now takes an RFC 3339 time"));
}
