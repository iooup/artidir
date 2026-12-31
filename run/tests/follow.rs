//! An agent that follows its folder (decision 51, `run/README.md`): a
//! change runs, once it has stayed as it is for thirty seconds, and only
//! for an agent the user enabled so. The service is driven a look at a
//! time, at times the test names.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_run::state::Cause;
use common::*;
use serde_json::Value;
use std::time::SystemTime;

const DESK: &str = "\"main:apps/desk/data/receipts.json\"";
const NOTES: &str = "\"main:apps/notes/data/today.md\"";

/// What a test agent runs to say which of its versions ran.
fn says(word: &str) -> String {
    format!("echo {word} >> state/ran")
}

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

fn status_of(lab: &Lab, name: &str) -> Value {
    lab.status()["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == name)
        .unwrap()
        .clone()
}

/// Enables `name` each minute, following its folder.
fn follow(lab: &Lab, name: &str) {
    let folder = format!("ws/agents/{name}");
    ok(&lab.run(&["enable", &folder, "--every", "PT1M", "--follow", "--yes"]));
}

#[test]
fn a_changed_folder_starts_as_it_is_now_only_when_it_is_followed() {
    let lab = Lab::new();
    let followed = lab.agent("followed", NOTES, &says("old"));
    let fixed = lab.agent("fixed", NOTES, &says("old"));
    follow(&lab, "followed");
    ok(&lab.run(&["enable", "ws/agents/fixed", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    for name in ["followed", "fixed"] {
        lab.file(
            &format!("ws/agents/{name}/run/run.sh"),
            &run_sh(&says("new")),
        );
    }

    // Due, and changed: the followed one waits until it settles, what
    // made it due kept; the other is refused, as it is without --follow.
    let done = service.tick(at(t0, 61));
    assert!(done.started.is_empty(), "{done:?}");
    assert_eq!(done.refused, vec![fixed.clone()]);
    assert!(status_of(&lab, "followed")["held"].is_string());
    assert!(service.tick(at(t0, 90)).started.is_empty());

    let done = service.tick(at(t0, 91));
    assert_eq!(done.started, vec![(followed.clone(), Cause::Rhythm)]);
    service.wait_all();
    assert_eq!(lab.read("ws/agents/followed/state/ran"), "new\n");
    assert_eq!(lab.read("ws/agents/fixed/state/ran"), "");
    // It says when it took it and what changed, in no run record.
    let s = status_of(&lab, "followed");
    assert_eq!(s["follows"], true);
    assert_eq!(s["state"], "ready");
    assert_eq!(s["changes"], Value::Null);
    assert_eq!(s["taken"]["changes"], "run/run.sh changed");
    assert!(s["taken"]["at"].is_string(), "{s}");
    assert_eq!(lab.records(&followed), Vec::<String>::new());
    let s = status_of(&lab, "fixed");
    assert_eq!(s["follows"], false);
    assert_eq!(s["taken"], Value::Null);

    // As it was taken, it starts at once; enabled again without --follow,
    // a change starts nothing.
    assert_eq!(service.tick(at(t0, 152)).started.len(), 1);
    service.wait_all();
    ok(&lab.run(&["enable", "ws/agents/followed", "--every", "PT1M"]));
    lab.file("ws/agents/followed/TASK.md", "Do another task.\n");
    let t1 = SystemTime::now();
    let done = service.tick(at(t1, 400));
    assert!(done.started.is_empty(), "{done:?}");
    assert!(done.refused.contains(&followed));
}

#[test]
fn a_folder_still_being_saved_waits_and_what_was_asked_of_it_is_not_lost() {
    let lab = Lab::new();
    lab.app("ws", "desk");
    let a = lab.agent("a", DESK, &says("old"));
    ok(&lab.run(&["enable", "ws/agents/a", "--follow", "--yes"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    service.tick(at(t0, 1));
    // Half saved as the user presses the button, an editor's lock beside
    // it, and saved whole later.
    let lock = a.join("run/.#run.sh");
    std::os::unix::fs::symlink("someone@here.1", &lock).unwrap();
    lab.file("ws/apps/desk/data/outbox/m-1.json", "{}");
    let done = service.tick(at(t0, 2));
    assert!(
        done.started.is_empty() && done.refused.is_empty(),
        "{done:?}"
    );
    std::fs::remove_file(&lock).unwrap();
    lab.file("ws/agents/a/run/run.sh", &run_sh(&says("whole")));
    for seconds in [32, 33, 62] {
        let done = service.tick(at(t0, seconds));
        assert!(
            done.started.is_empty() && done.refused.is_empty(),
            "{seconds}: {done:?}"
        );
    }
    // The service ended meanwhile: the next one starts what waits.
    drop(service);
    let mut service = lab.service();
    let done = service.tick(at(t0, 63));
    assert_eq!(done.started, vec![(a, Cause::Outbox)]);
    service.wait_all();
    assert_eq!(lab.read("ws/agents/a/state/ran"), "whole\n");
}

#[test]
fn a_folder_enable_would_refuse_starts_nothing_and_says_why_once() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, &says("old"));
    let b = lab.agent("b", NOTES, &says("old"));
    let c = lab.agent("c", NOTES, &says("old"));
    for name in ["a", "b", "c"] {
        follow(&lab, name);
    }
    let t0 = SystemTime::now();
    let mut service = lab.service();
    // No runner any more; a page in the folder, which makes it an app; and
    // a folder a link leads to.
    std::fs::remove_file(a.join("run/run.sh")).unwrap();
    lab.file("ws/agents/b/app.html", "<!doctype html><p>page</p>");
    std::fs::rename(&c, lab.path("elsewhere/c")).unwrap();
    std::os::unix::fs::symlink(lab.path("elsewhere/c"), &c).unwrap();
    lab.file("elsewhere/c/run/run.sh", &run_sh(&says("planted")));
    for seconds in [61, 91, 92, 151, 211] {
        let done = service.tick(at(t0, seconds));
        assert!(done.started.is_empty(), "{seconds}: {done:?}");
    }
    for (agent, why) in [(&a, "it has no run/run.sh"), (&b, "is an app")] {
        let records = lab.records(agent);
        assert_eq!(records.len(), 1, "{records:?}");
        let record: Value =
            serde_json::from_slice(&std::fs::read(agent.join("runs").join(&records[0])).unwrap())
                .unwrap();
        assert_eq!(record["outcome"], "failed");
        assert!(record["note"].as_str().unwrap().contains(why), "{record}");
    }
    assert!(!lab.path("elsewhere/c/runs").exists());
    assert_eq!(lab.read("elsewhere/c/state/ran"), "");

    // Another reason is said too, once it has settled.
    lab.file("ws/agents/a/run/run.sh", &run_sh(&says("mended")));
    lab.file("ws/agents/a/data/x.txt", "x");
    for seconds in 271..=301 {
        let done = service.tick(at(t0, seconds));
        assert!(done.started.is_empty(), "{seconds}: {done:?}");
        assert_eq!(done.refused.contains(&a), seconds == 301, "{seconds}");
    }
    let records = lab.records(&a);
    assert_eq!(records.len(), 2, "{records:?}");

    // Mended, it starts again with nothing enabled anew.
    std::fs::remove_dir_all(a.join("data")).unwrap();
    let mut started = Vec::new();
    for seconds in 361..=391 {
        started.extend(service.tick(at(t0, seconds)).started);
    }
    service.wait_all();
    assert_eq!(started, vec![(a, Cause::Rhythm)]);
    assert_eq!(lab.read("ws/agents/a/state/ran"), "mended\n");
}

#[test]
fn enable_follow_says_what_it_means_and_does_nothing_without_a_yes() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    let card = std::fs::read(a.join("arti.json")).unwrap();
    let said = ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1H", "--follow"]));
    assert!(said.contains("whoever can write this folder"), "{said}");
    assert!(
        said.contains("artidir-run enable ws/agents/a --every PT1H --follow --yes"),
        "{said}"
    );
    assert_eq!(std::fs::read(a.join("arti.json")).unwrap(), card);
    assert!(lab.status()["agents"].as_array().unwrap().is_empty());
    assert!(lab.copies().is_empty());

    follow(&lab, "a");
    assert_eq!(status_of(&lab, "a")["follows"], true);

    // What it says to run is one a shell reads as it was asked.
    std::fs::rename(&a, lab.ws("agents/my b")).unwrap();
    let said = ok(&lab.run(&["enable", "ws/agents/my b", "--follow"]));
    assert!(
        said.contains("artidir-run enable 'ws/agents/my b' --follow --yes"),
        "{said}"
    );
}

#[test]
fn a_folder_an_agent_a_device_or_a_page_may_write_in_is_never_followed() {
    let lab = Lab::new();
    // An app itself, in an app, in the folder of a manifest that names an
    // entry or cannot be read, holding an app, and holding a `data/`,
    // which a create-only folder may be given.
    lab.agent("page", NOTES, COUNTS);
    lab.file("ws/agents/page/app.html", "<!doctype html><p>page</p>");
    for (app, manifest) in [
        ("inside", None),
        ("named", Some(r#"{"arti":2,"entry":"page.html"}"#)),
        ("broken", Some("{")),
    ] {
        lab.agent("moved", NOTES, COUNTS);
        let below = lab.ws(&format!("apps/{app}/lab/worker"));
        std::fs::create_dir_all(below.parent().unwrap()).unwrap();
        std::fs::rename(lab.ws("agents/moved"), &below).unwrap();
        match manifest {
            None => lab.file(&format!("ws/apps/{app}/app.html"), "<!doctype html>"),
            Some(text) => lab.file(&format!("ws/apps/{app}/arti.json"), text),
        }
    }
    lab.agent("holds", NOTES, COUNTS);
    lab.file("ws/agents/holds/ui/app.html", "<!doctype html>");
    lab.agent("fed", NOTES, COUNTS);
    std::fs::create_dir_all(lab.ws("agents/fed/Data")).unwrap();
    for folder in [
        "agents/page",
        "apps/inside/lab/worker",
        "apps/named/lab/worker",
        "apps/broken/lab/worker",
        "agents/holds",
        "agents/fed",
    ] {
        let folder = format!("ws/{folder}");
        let why = refused(&lab.run(&["enable", &folder, "--follow", "--yes"]));
        assert!(why.contains("cannot follow"), "{folder}: {why}");
        assert!(why.contains("nothing was enabled"), "{folder}: {why}");
        // The same folder, as it is now, is taken without it.
        ok(&lab.run(&["enable", &folder]));
    }
}

#[test]
fn what_was_taken_outlives_other_commands_and_the_service_that_took_it() {
    let lab = Lab::new();
    lab.agent("a", NOTES, &says("old"));
    lab.agent("b", NOTES, COUNTS);
    follow(&lab, "a");
    let t0 = SystemTime::now();
    let mut service = lab.service();
    lab.file("ws/agents/a/run/run.sh", &run_sh(&says("new")));
    service.tick(at(t0, 61));
    assert_eq!(service.tick(at(t0, 91)).started.len(), 1);
    service.wait_all();

    // Another agent enabled and disabled removes no copy a followed one
    // runs from, and a service that starts later runs the same.
    ok(&lab.run(&["enable", "ws/agents/b"]));
    ok(&lab.run(&["disable", "b"]));
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 152)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.read("ws/agents/a/state/ran"), "new\nnew\n");

    // Disabled, none of its copies stays.
    ok(&lab.run(&["disable", "a"]));
    assert!(lab.copies().is_empty(), "{:?}", lab.copies());
}
