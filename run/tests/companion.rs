//! The companion as the user meets it (decision 51): what `enable` takes and
//! refuses, what starts a run and what does not, and what it writes.
//! Each test works in a lab of scratch folders; the service is driven a
//! look at a time, at times the test names, so no test waits for a
//! rhythm or a gap.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_run::commands::{self, Out, REFUSED};
use artidir_run::state::Cause;
use common::*;
use serde_json::{Value, json};
use std::time::SystemTime;

const DESK: &str = "\"main:apps/desk/data/receipts.json\"";
/// A fill of a data file whose app has no outbox: an agent that watches
/// nothing.
const NOTES: &str = "\"main:apps/notes/data/today.md\"";

fn ok(out: &std::process::Output) -> String {
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    text(&out.stdout)
}

fn refused(out: &std::process::Output) -> String {
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    text(&out.stderr)
}

fn agent_status<'a>(status: &'a Value, name: &str) -> &'a Value {
    status["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == name)
        .unwrap_or_else(|| panic!("{name} is not in {status}"))
}

#[test]
fn enable_refuses_what_is_not_an_agent_of_this_machine_and_changes_nothing() {
    let lab = Lab::new();
    // No card; a card and no run/run.sh; a cloud agent; a link out.
    lab.file("ws/agents/plain/notes.md", "notes\n");
    let a = lab.agent("no-script", NOTES, COUNTS);
    std::fs::remove_file(a.join("run/run.sh")).unwrap();
    let cloud = lab.agent("cloud", NOTES, COUNTS);
    let card = lab
        .read("ws/agents/cloud/arti.json")
        .replace("this-mac", "cloud");
    lab.file("ws/agents/cloud/arti.json", &card);
    let linked = lab.agent("linked", NOTES, COUNTS);
    std::os::unix::fs::symlink(lab.path("elsewhere"), linked.join("lib")).unwrap();
    let deep = lab.agent("deep", NOTES, COUNTS);
    std::fs::create_dir_all(deep.join("tools")).unwrap();
    std::os::unix::fs::symlink("../TASK.md", deep.join("tools/task.md")).unwrap();
    lab.agent("invalid", NOTES, COUNTS);
    lab.agent("no-fills", "", COUNTS);
    let card = lab
        .read("ws/agents/invalid/arti.json")
        .replace("this-mac", "mars");
    lab.file("ws/agents/invalid/arti.json", &card);

    for (folder, says) in [
        ("ws/agents/plain", "no card"),
        ("ws/agents/no-script", "no run/run.sh"),
        ("ws/agents/cloud", "the cloud"),
        ("ws/agents/linked", "lib is a symbolic link"),
        ("ws/agents/deep", "tools/task.md is a symbolic link"),
        ("ws/agents/invalid", "artidir check"),
        ("ws/agents/no-fills", "artidir check"),
        ("ws/agents/none", "no folder"),
        ("main:agents/cloud", "by its path"),
    ] {
        let before = lab.read(&format!("{folder}/arti.json"));
        let err = refused(&lab.run(&["enable", folder]));
        assert!(err.contains(says), "{folder}: {err}");
        assert_eq!(lab.read(&format!("{folder}/arti.json")), before, "{folder}");
    }
    assert!(lab.status()["agents"].as_array().unwrap().is_empty());
    assert!(!cloud.join("runs").exists());
}

#[test]
fn a_link_inside_state_or_runs_is_the_agents_own_and_is_not_read() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    std::fs::create_dir_all(a.join("state")).unwrap();
    std::fs::create_dir_all(a.join("runs")).unwrap();
    std::os::unix::fs::symlink(lab.path("elsewhere"), a.join("state/cache")).unwrap();
    std::os::unix::fs::symlink(lab.path("elsewhere"), a.join("runs/old")).unwrap();
    ok(&lab.run(&["enable", "ws/agents/a"]));
}

#[test]
fn enable_and_disable_set_the_runner_and_keep_every_other_byte_of_the_card() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    let a = lab.agent("a", DESK, COUNTS);
    let card = "{\n  \"arti\": 2,\n  \"x-first\": [1, 2.50, 12345678901234567890],\n  \"agent\": {\n    \"x-own\": { \"keep\": true },\n    \"runner\": \"by hand: sh run/run.sh, claude -p\",\n    \"fills\": [\"main:apps/desk/data/receipts.json\"],\n    \"where\": \"this-mac\"\n  },\n  \"name\": \"A\"\n}\n";
    lab.file("ws/agents/a/arti.json", card);

    let said = ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1H"]));
    assert!(
        said.contains("watches main:apps/desk/data/outbox"),
        "{said}"
    );
    let runner = "artidir-run: run/run.sh every 1 hour and when its outbox changes, claude -p";
    assert_eq!(
        lab.read("ws/agents/a/arti.json"),
        card.replace("by hand: sh run/run.sh, claude -p", runner)
    );
    ok(&lab.run(&["disable", "a"]));
    assert_eq!(lab.read("ws/agents/a/arti.json"), card);
    assert!(lab.status()["agents"].as_array().unwrap().is_empty());
    assert!(lab.starts(&a).is_empty());
}

#[test]
fn an_agent_with_no_schedule_claims_no_expect() {
    let lab = Lab::new();
    lab.agent(
        "a",
        "{ \"ref\": \"main:apps/desk/data/weekly.json\", \"expect\": \"P8D\" }",
        COUNTS,
    );
    let card = lab
        .read("ws/agents/a/arti.json")
        .replace("\"where\"", "\"expect\": \"P1D\",\n    \"where\"");
    lab.file("ws/agents/a/arti.json", &card);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    let now: Value = serde_json::from_str(&lab.read("ws/agents/a/arti.json")).unwrap();
    assert_eq!(now["agent"].get("expect"), None);
    assert_eq!(
        now["agent"]["fills"],
        json!([{ "ref": "main:apps/desk/data/weekly.json" }])
    );
    assert_eq!(
        now["agent"]["runner"],
        "artidir-run: run/run.sh when started with artidir-run start"
    );
}

#[test]
fn the_rhythm_starts_the_run_as_enabled_with_its_own_id() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert!(service.tick(at(t0, 10)).started.is_empty());
    let done = service.tick(at(t0, 61));
    assert_eq!(done.started, vec![(a.clone(), Cause::Rhythm)]);
    service.wait_all();
    assert!(service.tick(at(t0, 100)).started.is_empty());
    assert_eq!(service.tick(at(t0, 122)).started.len(), 1);
    service.wait_all();
    let ids = lab.starts(&a);
    assert_eq!(ids.len(), 2);
    for id in &ids {
        assert!(
            id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{id}"
        );
    }
    assert_ne!(ids[0], ids[1]);
    let status = lab.status();
    let s = agent_status(&status, "a");
    assert_eq!(s["lastStart"]["by"], "rhythm");
    assert_eq!(s["running"], false);
}

/// A run executes the copy, and is told the agent's own folder, as the
/// companion checked it, in a variable it alone sets: a run never reads a
/// link to find where it may write.
#[test]
fn a_run_is_given_the_folder_it_runs_for() {
    let lab = Lab::new();
    let a = lab.agent(
        "a",
        NOTES,
        r#"printf '%s\n' "$ARTIDIR_RUN_FOLDER" "$(pwd -P)" > state/folder"#,
    );
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    service.wait_all();
    let said = lab.read("ws/agents/a/state/folder");
    let said: Vec<&str> = said.lines().collect();
    assert_eq!(
        said[0],
        std::fs::canonicalize(&a).unwrap().to_str().unwrap()
    );
    assert_eq!(said[1], lab.copy().to_str().unwrap(), "it runs in the copy");
}

#[test]
fn a_change_to_the_folder_starts_nothing_and_is_recorded_once_for_each_change() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    lab.file("ws/agents/a/TASK.md", "Do another task.\n");
    let done = service.tick(at(t0, 61));
    assert!(done.started.is_empty());
    assert_eq!(done.refused, vec![a.clone()]);
    let records = lab.records(&a);
    assert_eq!(records.len(), 1);
    let name = &records[0];
    assert!(
        name.ends_with("Z-artidir-run.json") && name.len() == 33,
        "{name}"
    );
    let record: Value =
        serde_json::from_slice(&std::fs::read(a.join("runs").join(name)).unwrap()).unwrap();
    assert_eq!(record["version"], 1);
    assert_eq!(record["outcome"], "failed");
    assert_eq!(record["job"], "artidir-run");
    assert!(
        record["note"].as_str().unwrap().contains("TASK.md changed"),
        "{record}"
    );
    assert!(record["start"].as_str().unwrap().ends_with('Z'));
    let status = lab.status();
    let s = agent_status(&status, "a");
    assert_eq!(s["state"], "changed");
    assert_eq!(s["changes"], "TASK.md changed");
    assert_eq!(s["lastRefusal"]["why"], "changed");

    // The same change again: refused, not recorded again.
    assert_eq!(service.tick(at(t0, 122)).refused.len(), 1);
    assert_eq!(lab.records(&a).len(), 1);
    // A file added, then a link: each recorded once.
    lab.file("ws/agents/a/helper.py", "print(1)\n");
    assert_eq!(service.tick(at(t0, 183)).refused.len(), 1);
    assert_eq!(lab.records(&a).len(), 2);
    std::os::unix::fs::symlink(lab.path("elsewhere"), a.join("data")).unwrap();
    assert_eq!(service.tick(at(t0, 244)).refused.len(), 1);
    assert_eq!(lab.records(&a).len(), 3);
    assert!(lab.starts(&a).is_empty());

    // Enabled again as it is now, it starts.
    std::fs::remove_file(a.join("data")).unwrap();
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t1 = SystemTime::now();
    assert_eq!(service.tick(at(t1, 61)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1);
}

#[test]
fn a_folder_finder_opened_is_as_it_was_enabled() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    lab.file("ws/agents/a/.DS_Store", "finder");
    lab.file("ws/agents/a/run/.DS_Store", "finder");
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1);
    assert_eq!(agent_status(&lab.status(), "a")["state"], "ready");
}

#[test]
fn a_burst_in_the_outbox_starts_one_run_and_the_next_after_the_gap() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    let a = lab.agent("a", DESK, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert!(service.tick(at(t0, 0)).started.is_empty());
    for n in 0..3 {
        lab.file(&format!("ws/apps/desk/data/outbox/{n}.json"), "{}");
    }
    assert_eq!(
        service.tick(at(t0, 1)).started,
        vec![(a.clone(), Cause::Outbox)]
    );
    service.wait_all();
    for n in 3..5 {
        lab.file(&format!("ws/apps/desk/data/outbox/{n}.json"), "{}");
    }
    assert!(service.tick(at(t0, 2)).started.is_empty());
    assert!(service.tick(at(t0, 10)).started.is_empty());
    assert_eq!(service.tick(at(t0, 11)).started.len(), 1);
    service.wait_all();
    // A file taken away, or a writer's hidden file, is no change.
    std::fs::remove_file(lab.ws("apps/desk/data/outbox/0.json")).unwrap();
    lab.file("ws/apps/desk/data/outbox/.artidir-tmp-x", "{}");
    assert!(service.tick(at(t0, 40)).started.is_empty());
    assert_eq!(lab.starts(&a).len(), 2);
}

#[test]
fn files_waiting_when_the_service_starts_start_one_run() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    let a = lab.agent("a", DESK, COUNTS);
    lab.file("ws/apps/desk/data/outbox/waiting.json", "{}");
    ok(&lab.run(&["enable", "ws/agents/a"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 0)).started.len(), 1);
    service.wait_all();
    assert!(service.tick(at(t0, 30)).started.is_empty());
    assert_eq!(lab.starts(&a).len(), 1);
}

#[test]
fn fills_changed_after_enable_add_no_watch_until_it_is_enabled_again() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    lab.app("ws", "other");
    let a = lab.agent("a", DESK, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    let card = lab.read("ws/agents/a/arti.json").replace(
        DESK,
        &format!("{DESK}, \"main:apps/other/data/receipts.json\""),
    );
    lab.file("ws/agents/a/arti.json", &card);
    let t0 = SystemTime::now();
    let mut service = lab.service();
    service.tick(at(t0, 0));
    lab.file("ws/apps/other/data/outbox/x.json", "{}");
    assert!(service.tick(at(t0, 1)).started.is_empty());
    let status = lab.status();
    let s = agent_status(&status, "a");
    assert_eq!(s["cardDiffers"], true);
    assert_eq!(
        s["watches"],
        json!([{ "ref": "main:apps/desk/data/outbox", "moved": false }])
    );
    lab.file("ws/apps/desk/data/outbox/x.json", "{}");
    assert_eq!(service.tick(at(t0, 2)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1);
}

#[test]
fn an_outbox_outside_the_agents_source_or_its_place_is_not_watched() {
    let lab = Lab::new();
    lab.file(
        "state/sources.json",
        &json!({ "version": 1, "sources": [{ "id": "other", "root": lab.path("ws2") }] })
            .to_string(),
    );
    lab.app("ws2", "far");
    // An app whose outbox reaches out of its data, and one reached
    // through a link that leaves the source.
    lab.file("ws/apps/up/app.html", "<!doctype html>");
    lab.file(
        "ws/apps/up/arti.json",
        r#"{"arti":2,"outbox":{"folder":"../../../elsewhere","receipts":"receipts.json"}}"#,
    );
    lab.app("elsewhere", "out");
    std::fs::create_dir_all(lab.ws("apps")).unwrap();
    std::os::unix::fs::symlink(lab.path("elsewhere/apps/out"), lab.ws("apps/out")).unwrap();
    let a = lab.agent(
        "a",
        "\"other:apps/far/data/receipts.json\", \"main:apps/up/data/receipts.json\", \"main:apps/out/data/receipts.json\"",
        COUNTS,
    );
    let said = ok(&lab.run(&["enable", "ws/agents/a"]));
    assert!(
        said.contains("does not watch other:apps/far/data/outbox"),
        "{said}"
    );
    let status = lab.status();
    let s = agent_status(&status, "a");
    assert_eq!(s["watches"], json!([]));
    let why: Vec<(String, String)> = s["notWatched"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            (
                u["ref"].as_str().unwrap().to_owned(),
                u["why"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert!(
        why.contains(&(
            "other:apps/far/data/outbox".to_owned(),
            "another_source".to_owned()
        )),
        "{why:?}"
    );
    assert!(
        why.contains(&(
            "main:apps/up/data/receipts.json".to_owned(),
            "not_its_place".to_owned()
        )),
        "{why:?}"
    );
    // An app reached through a link that leaves the source: `artidir`
    // will not read its manifest, so its outbox is never placed.
    assert!(
        why.contains(&(
            "main:apps/out/data/receipts.json".to_owned(),
            "unreadable".to_owned()
        )),
        "{why:?}"
    );
    assert_eq!(why.len(), 3, "{why:?}");
    let t0 = SystemTime::now();
    let mut service = lab.service();
    service.tick(at(t0, 0));
    lab.file("ws2/apps/far/data/outbox/x.json", "{}");
    lab.file("elsewhere/apps/out/data/outbox/x.json", "{}");
    lab.file("elsewhere/y.json", "{}");
    assert!(service.tick(at(t0, 1)).started.is_empty());
    assert!(lab.starts(&a).is_empty());
}

#[test]
fn two_starts_leave_one_run_going() {
    use std::os::unix::process::CommandExt;
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, &format!("{COUNTS}\n{WAITS}"));
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    // A run by hand holds the agent's lock, in a group of its own as the
    // companion's runs are, so the lab ends it if the test does not.
    let mut by_hand = std::process::Command::new("/bin/sh")
        .arg(a.join("run/run.sh"))
        .process_group(0)
        .current_dir(&a)
        .env_clear()
        .env("HOME", lab.path("h"))
        .env("PATH", "/usr/bin:/bin")
        .spawn()
        .unwrap();
    until("the run by hand", || lab.starts(&a).len() == 1);
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1, "run.sh's lock let a second run in");
    lab.file("ws/agents/a/state/release", "");
    by_hand.wait().unwrap();
    std::fs::remove_file(a.join("state/release")).unwrap();

    // The service's own run still going holds the next start.
    assert_eq!(service.tick(at(t0, 122)).started.len(), 1);
    until("the service's run", || lab.starts(&a).len() == 2);
    assert!(service.tick(at(t0, 183)).started.is_empty());
    let status = lab.status();
    assert_eq!(
        agent_status(&status, "a")["held"],
        "its last run is still going"
    );
    lab.file("ws/agents/a/state/release", "");
    service.wait_all();
    assert_eq!(service.tick(at(t0, 184)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 3);
}

#[test]
fn disable_stops_the_next_start() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    service.wait_all();
    ok(&lab.run(&["disable", "ws/agents/a"]));
    assert!(service.tick(at(t0, 600)).started.is_empty());
    assert_eq!(lab.starts(&a).len(), 1);
    assert!(
        lab.read("ws/agents/a/arti.json")
            .contains("\"by hand: sh run/run.sh\"")
    );
    let err = refused(&lab.run(&["disable", "a"]));
    assert!(err.contains("not enabled"), "{err}");
}

#[test]
fn an_outbox_is_watched_only_where_artidir_placed_it() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    lab.file("elsewhere/watched/.keep", "");
    // `artidir` answers for the outbox, and then a link to another folder
    // takes the outbox's place.
    let outbox = lab.ws("apps/desk/data/outbox");
    let swapping = lab.path("swapping-artidir");
    lab.file(
        "swapping-artidir",
        &format!(
            "#!/bin/sh\nout=$('{standin}' \"$@\"); code=$?\ncase \"$*\" in *artidir-run-probe*)\n  mv '{outbox}' '{outbox}.was' && ln -s '{elsewhere}' '{outbox}';;\nesac\nprintf '%s\\n' \"$out\"\nexit $code\n",
            standin = standin().display(),
            outbox = outbox.display(),
            elsewhere = lab.path("elsewhere/watched").display(),
        ),
    );
    std::fs::set_permissions(
        &swapping,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let a = lab.agent("a", DESK, COUNTS);
    ok(&lab.run_asking(&swapping, &["enable", "ws/agents/a"]));
    assert!(outbox.is_symlink(), "the stand-in did not swap the outbox");
    let status = lab.status();
    let s = agent_status(&status, "a");
    assert_eq!(s["watches"], json!([]), "{s}");
    assert_eq!(s["notWatched"][0]["why"], "not_its_place", "{s}");
    let t0 = SystemTime::now();
    let mut service = lab.service();
    service.tick(at(t0, 0));
    lab.file("elsewhere/watched/x.json", "{}");
    assert!(service.tick(at(t0, 11)).started.is_empty());
    assert!(lab.starts(&a).is_empty());
}

#[test]
fn an_apps_manifest_that_cannot_be_read_is_named_not_skipped() {
    let lab = Lab::new();
    lab.file("ws/apps/broken/app.html", "<!doctype html>");
    lab.file("ws/apps/broken/arti.json", "{ not json");
    lab.agent("a", "\"main:apps/broken/data/receipts.json\"", COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    let status = lab.status();
    let s = agent_status(&status, "a");
    assert_eq!(
        s["notWatched"],
        json!([{
            "ref": "main:apps/broken/data/receipts.json",
            "why": "unreadable",
            "note": "its app's arti.json could not be read: it is not JSON"
        }]),
        "{s}"
    );
}

#[test]
fn a_link_above_the_agents_folder_leads_nothing_the_companion_does_elsewhere() {
    let lab = Lab::new();
    lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    // `agents/` becomes a link to a copy of it, as it was, in an app's data.
    let copies = lab.ws("apps/notes/data/agents");
    std::fs::create_dir_all(copies.parent().unwrap()).unwrap();
    std::fs::rename(lab.ws("agents"), &copies).unwrap();
    std::os::unix::fs::symlink(&copies, lab.ws("agents")).unwrap();
    let copy = copies.join("a");
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert!(service.tick(at(t0, 61)).started.is_empty());
    service.wait_all();
    assert!(lab.starts(&copy).is_empty(), "it ran the copy");
    let status = lab.status();
    let s = agent_status(&status, "a");
    assert_eq!(s["state"], "changed", "{s}");
    assert!(s["changes"].as_str().unwrap().contains("link"), "{s}");
    // A changed copy: no record is written through the link.
    lab.file("ws/apps/notes/data/agents/a/TASK.md", "Do more.\n");
    assert!(service.tick(at(t0, 122)).started.is_empty());
    assert!(lab.records(&copy).is_empty(), "{:?}", lab.records(&copy));
    // `disable` takes it off the list, and writes no card through the link.
    let card = lab.read("ws/apps/notes/data/agents/a/arti.json");
    let err = refused(&lab.run(&["disable", "a"]));
    assert!(err.contains("where it was enabled"), "{err}");
    assert_eq!(lab.read("ws/apps/notes/data/agents/a/arti.json"), card);
    assert!(lab.status()["agents"].as_array().unwrap().is_empty());
}

#[test]
fn disable_writes_no_card_of_a_folder_put_in_the_agents_place() {
    let lab = Lab::new();
    lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    // Another agent the companion runs, and a link to it where `a` was.
    let b = lab.agent("b", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/b"]));
    std::fs::rename(lab.ws("agents/a"), lab.path("elsewhere/a")).unwrap();
    std::os::unix::fs::symlink(&b, lab.ws("agents/a")).unwrap();
    let card = lab.read("ws/agents/b/arti.json");
    // By its path as typed, which a link now leads to `b`: it is still `a`.
    refused(&lab.run(&["disable", "ws/agents/a"]));
    assert_eq!(lab.read("ws/agents/b/arti.json"), card);
    let status = lab.status();
    let names: Vec<&str> = status["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["b"]);
}

#[test]
fn disable_writes_no_card_where_a_file_took_the_folders_place() {
    let lab = Lab::new();
    lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    std::fs::rename(lab.ws("agents/a"), lab.path("elsewhere-a")).unwrap();
    lab.file("ws/agents/a", "not a folder\n");
    let err = refused(&lab.run(&["disable", "a"]));
    assert!(err.contains("no longer a folder"), "{err}");
    assert_eq!(lab.read("ws/agents/a"), "not a folder\n");
    assert!(lab.status()["agents"].as_array().unwrap().is_empty());
}

#[test]
fn the_list_outlives_the_service_and_start_asks_the_one_that_runs() {
    let mut lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    let err = refused(&lab.run(&["start", "a"]));
    assert!(err.contains("no service runs"), "{err}");

    let first = lab.serve();
    until("the service", || lab.status()["service"]["running"] == true);
    let err = refused(&lab.run(&["serve"]));
    assert!(err.contains("another artidir-run serve runs"), "{err}");
    ok(&lab.run(&["start", "a"]));
    until("the run", || lab.starts(&a).len() == 1);
    until("the status", || {
        agent_status(&lab.status(), "a")["lastStart"]["by"] == "start"
    });
    lab.stop(first);
    until("the service to stop", || {
        lab.status()["service"]["running"] == false
    });
    assert_eq!(agent_status(&lab.status(), "a")["ref"], "main:agents/a");

    lab.serve();
    until("the service again", || {
        lab.status()["service"]["running"] == true
    });
    ok(&lab.run(&["start", "main:agents/a"]));
    until("the second run", || lab.starts(&a).len() == 2);
}

#[test]
fn a_list_that_cannot_be_read_starts_nothing_and_is_never_written_over() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let list = lab.home().join("agents.json");
    let whole = std::fs::read_to_string(&list).unwrap();
    std::fs::write(&list, "{ not json").unwrap();
    let mut service = lab.service();
    assert!(service.tick(at(t0, 61)).started.is_empty());
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "{ not json");
    assert!(lab.status()["list"].as_str().unwrap().contains("not JSON"));
    let out = lab.run(&["enable", "ws/agents/a"]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let out = lab.run(&["disable", "a"]);
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "{ not json");

    // An entry that is not whole starts nothing, and nothing writes over
    // the list that holds it.
    let mut value: Value = serde_json::from_str(&whole).unwrap();
    value["agents"][0].as_object_mut().unwrap().remove("digest");
    let broken = value.to_string();
    std::fs::write(&list, &broken).unwrap();
    assert!(service.tick(at(t0, 122)).started.is_empty());
    assert_eq!(agent_status(&lab.status(), "a")["state"], "not_whole");
    // Nor does it remove the copy of an entry it cannot read whole.
    assert_eq!(lab.copies().len(), 1);
    assert_eq!(lab.run(&["disable", "a"]).status.code(), Some(3));
    assert_eq!(std::fs::read_to_string(&list).unwrap(), broken);
    assert!(lab.starts(&a).is_empty());
}

#[test]
fn a_start_asked_before_the_services_file_was_lost_is_not_carried_out() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    std::fs::create_dir_all(lab.home()).unwrap();
    // Stand in for a service that holds the serve lock.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lab.home().join("serve.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    ok(&lab.run(&["start", "a"]));
    std::fs::write(lab.home().join("status.json"), "{ not json").unwrap();
    let mut service = lab.service();
    assert!(service.tick(SystemTime::now()).started.is_empty());
    assert!(lab.starts(&a).is_empty());
    // A start asked after it is carried out.
    ok(&lab.run(&["start", "a"]));
    assert_eq!(service.tick(SystemTime::now()).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1);
}

/// Holds the serve lock, as a running service does, so `start` is taken.
fn hold_serve_lock(lab: &Lab) -> std::fs::File {
    std::fs::create_dir_all(lab.home()).unwrap();
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lab.home().join("serve.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    lock
}

#[test]
fn a_start_carried_out_is_not_carried_out_again_when_the_services_file_is_gone() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    // As `serve` does: the service, then its lock, then a `start`.
    let mut service = lab.service();
    let _lock = hold_serve_lock(&lab);
    ok(&lab.run(&["start", "a"]));
    assert_eq!(service.tick(SystemTime::now()).started.len(), 1);
    service.wait_all();
    drop(service);
    std::fs::remove_file(lab.home().join("status.json")).unwrap();
    let mut service = lab.service();
    assert!(service.tick(SystemTime::now()).started.is_empty());
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1);
}

#[test]
fn a_lost_services_file_takes_no_start_even_when_the_list_was_unreadable_first() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a"]));
    let _lock = hold_serve_lock(&lab);
    ok(&lab.run(&["start", "a"]));
    std::fs::write(lab.home().join("status.json"), "{ not json").unwrap();
    let list = lab.home().join("agents.json");
    let kept = std::fs::read(&list).unwrap();
    std::fs::write(&list, "{ not json").unwrap();
    let mut service = lab.service();
    assert!(service.tick(SystemTime::now()).started.is_empty());
    std::fs::write(&list, kept).unwrap();
    assert!(service.tick(SystemTime::now()).started.is_empty());
    service.wait_all();
    assert!(lab.starts(&a).is_empty());
}

#[test]
fn a_record_that_could_not_be_written_is_written_at_the_next_try() {
    use std::os::unix::fs::PermissionsExt;
    if root() {
        // Root passes every permission: there is nothing to refuse it.
        return;
    }
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    std::fs::create_dir_all(a.join("runs")).unwrap();
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    lab.file("ws/agents/a/TASK.md", "Changed.\n");
    std::fs::set_permissions(a.join("runs"), std::fs::Permissions::from_mode(0o555)).unwrap();
    assert_eq!(service.tick(at(t0, 61)).refused.len(), 1);
    std::fs::set_permissions(a.join("runs"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(lab.records(&a).is_empty());
    assert_eq!(service.tick(at(t0, 122)).refused.len(), 1);
    assert_eq!(lab.records(&a).len(), 1);
}

#[test]
fn status_names_no_path() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    lab.agent("a", DESK, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1H"]));
    let out = lab.run(&["status", "--json"]);
    let said = ok(&out);
    assert!(!said.contains(lab.root.to_str().unwrap()), "{said}");
    let status: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(status["reportVersion"], 1);
    let s = agent_status(&status, "a");
    assert_eq!(s["ref"], "main:agents/a");
    assert_eq!(s["every"], "PT1H");
    assert_eq!(s["state"], "ready");
    let plain = ok(&lab.run(&["status"]));
    assert!(!plain.contains(lab.root.to_str().unwrap()), "{plain}");
    assert!(
        plain.contains("watches main:apps/desk/data/outbox"),
        "{plain}"
    );
}

#[test]
fn install_shows_the_service_whole_and_changes_nothing_without_yes() {
    let lab = Lab::new();
    let shown = ok(&lab.run(&["install"]));
    assert!(shown.contains("Nothing was changed"), "{shown}");
    assert!(shown.contains("serve"), "{shown}");
    // The plan names the program it runs, here the stand-in.
    let program = lab.path("manager").to_string_lossy().into_owned();
    assert!(shown.contains(&format!("$ {program} ")), "{shown}");
    assert!(
        !shown.contains("$ launchctl") && !shown.contains("$ systemctl"),
        "{shown}"
    );
    assert_eq!(std::fs::read_dir(lab.path("services")).unwrap().count(), 0);
    assert!(!lab.path("manager.log").exists());

    let done = ok(&lab.run(&["install", "--yes"]));
    let files: Vec<_> = std::fs::read_dir(lab.path("services"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    let content = std::fs::read_to_string(&files[0]).unwrap();
    let as_shown: String = content.lines().map(|l| format!("    {l}\n")).collect();
    assert!(
        shown.contains(&as_shown),
        "the file differs from what was shown"
    );
    assert!(done.contains("installed"), "{done}");
    assert!(content.contains(&lab.home().to_string_lossy().into_owned()));
    let log = lab.read("manager.log");
    assert!(!log.is_empty());
    assert!(lab.status()["service"]["installed"] == true);

    let shown = ok(&lab.run(&["uninstall"]));
    assert!(shown.contains("Nothing was changed"), "{shown}");
    assert!(shown.contains(&format!("$ {program} ")), "{shown}");
    assert!(files[0].exists());
    ok(&lab.run(&["uninstall", "--yes"]));
    assert!(!files[0].exists());
    assert!(lab.read("manager.log").lines().count() > log.lines().count());
    assert!(lab.status()["service"]["installed"] == false);
}

#[test]
fn a_service_from_an_apps_bundle_names_the_link_and_never_the_bundle() {
    let lab = Lab::new();
    // As the Mac app ships it: an app that moves or is replaced takes its
    // bundle's paths with it, and the link is what the user keeps.
    let shipped = lab.path("h/Applications/artidir.app/Contents/MacOS/artidir-run");
    std::fs::create_dir_all(shipped.parent().unwrap()).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_artidir-run"), &shipped).unwrap();
    let why = refused(&lab.run_from(&shipped, &["install", "--yes"]));
    assert!(why.contains("Command-line tool"), "{why}");
    assert_eq!(std::fs::read_dir(lab.path("services")).unwrap().count(), 0);

    let link = lab.path("h/.local/bin/artidir-run");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&shipped, &link).unwrap();
    for program in [&link, &shipped] {
        let shown = ok(&lab.run_from(program, &["install"]));
        assert!(shown.contains(&*link.to_string_lossy()), "{shown}");
        assert!(!shown.contains("artidir.app"), "{shown}");
    }
}

#[test]
fn nothing_runs_as_root() {
    let lab = Lab::new();
    lab.agent("a", NOTES, COUNTS);
    let ctx = lab.context(0);
    let (mut o, mut e) = (Vec::new(), Vec::new());
    let mut out = Out {
        out: &mut o,
        err: &mut e,
    };
    let args = ["ws/agents/a".to_owned()];
    assert_eq!(commands::enable(&ctx, &args, 0, &mut out), REFUSED);
    assert_eq!(commands::start(&ctx, &args, &mut out), REFUSED);
    assert_eq!(commands::disable(&ctx, &args, &mut out), REFUSED);
    assert_eq!(
        commands::service_file(&ctx, &["--yes".to_owned()], true, &mut out),
        REFUSED
    );
    assert_eq!(commands::serve(&ctx, &mut out, |_| false), REFUSED);
    assert!(text(&e).contains("never as root"));
    assert!(!lab.home().join("agents.json").exists());
    assert_eq!(std::fs::read_dir(lab.path("services")).unwrap().count(), 0);
    assert!(lab.read("ws/agents/a/arti.json").contains("by hand"));
}

/// `status` as root reads nothing, of the list or of an agent's folder,
/// and says so: no list is root's own, and a walk of a user's folders as
/// root could be led by a link to open what the user could not.
#[test]
fn status_as_root_reads_nothing_and_says_so() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    lab.agent("a", DESK, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1H"]));
    let ctx = lab.context(0);
    for args in [vec![], vec!["--json".to_owned()]] {
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let mut out = Out {
            out: &mut o,
            err: &mut e,
        };
        assert_eq!(commands::status(&ctx, &args, &mut out), REFUSED, "{args:?}");
        assert!(o.is_empty(), "{args:?}: {}", text(&o));
        assert_eq!(
            text(&e),
            "artidir-run status: it runs as the user, never as root; run it as yourself\n"
        );
    }
}

#[test]
fn the_skill_names_only_the_companions_commands() {
    let commands = [
        "enable",
        "disable",
        "start",
        "status",
        "install",
        "uninstall",
        "serve",
        "version",
    ];
    let skill = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.agents/skills/artidir");
    let mut files = vec![skill.clone()];
    let mut named = 0;
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        // As a command is written: in backticks, or a line of a shell block.
        let uses = text
            .match_indices("`artidir-run ")
            .map(|(i, _)| &text[i + 13..])
            .chain(
                text.lines()
                    .filter_map(|l| l.trim_start().strip_prefix("artidir-run ")),
            );
        for rest in uses {
            let verb: String = rest
                .chars()
                .take_while(|c| c.is_ascii_lowercase())
                .collect();
            named += 1;
            assert!(
                commands.contains(&verb.as_str()),
                "{}: artidir-run {verb}",
                path.display()
            );
        }
    }
    assert!(named > 0, "the skill offers the companion");
}
