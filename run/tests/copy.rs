//! The copy of an agent's folder the companion keeps and runs (decision 51):
//! taken at `enable`, it is what a run executes, so a file changed
//! in the workspace while a run goes changes nothing the run executes;
//! the agent's own `state/`, `runs/`, and card stay in the workspace, the
//! copy linking to them; and a copy not as it was made starts nothing.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_run::kept;
use common::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::SystemTime;

const NOTES: &str = "\"main:apps/notes/data/today.md\"";
/// Whether the process `pid` still runs: not ended, nor ended and not
/// yet reaped.
fn running(pid: &str) -> bool {
    let seen = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let stat = text(&seen.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// A test that fails after its run began, before it lets the run go on,
/// leaves no run behind: its lab, dropped, ends each run still going.
#[test]
fn a_lab_dropped_midway_leaves_no_run_going() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, &format!("{COUNTS}\n{WAITS}"));
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let mut service = lab.service();
    assert_eq!(service.tick(at(SystemTime::now(), 61)).started.len(), 1);
    until("the run", || lab.starts(&a).len() == 1);
    let pid = lab.read("ws/agents/a/state/lock/pid").trim().to_owned();
    assert!(running(&pid), "{pid}");
    // As a failing test's lab is: no release was written.
    drop(lab);
    until("the run to end", || !running(&pid));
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

fn status_of(lab: &Lab, name: &str) -> Value {
    let status = lab.status();
    status["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("{name} is not in {status}"))
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777
}

/// Every entry below `dir`, by its path from `dir`: a file's bytes, or a
/// link's target, never followed.
fn entries(dir: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                let to = std::fs::read_link(&path).unwrap();
                out.insert(rel, format!("-> {}", to.display()));
            } else if meta.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(rel, text(&std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The shape `hosts/cli/tests/skills`' `kept_copy` makes for the worked
/// examples to run from: each file but the agent's `state/`, `runs/`,
/// card, and Finder's file, in a folder of the agent's own name, with
/// those three a link to the agent's own; owner-only.
#[test]
fn the_copy_is_the_folder_as_enabled_owner_only_its_own_folders_linked() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    lab.file("ws/agents/a/lib/helper.sh", "echo help\n");
    std::fs::set_permissions(
        a.join("lib/helper.sh"),
        std::fs::Permissions::from_mode(0o775),
    )
    .unwrap();
    std::fs::set_permissions(a.join("TASK.md"), std::fs::Permissions::from_mode(0o666)).unwrap();
    lab.file("ws/agents/a/.DS_Store", "finder");
    lab.file("ws/agents/a/lib/.DS_Store", "finder");
    lab.file("ws/agents/a/state/kept.txt", "the agent's own");
    lab.file("ws/agents/a/runs/r.json", "{}");
    ok(&lab.run(&["enable", "ws/agents/a"]));

    let copy = lab.copy();
    assert_eq!(copy.file_name().unwrap(), "a", "a run's ${{PWD##*/}}");
    let id = copy
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    assert!(id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    let link = |name: &str| format!("-> {}", a.join(name).display());
    let expected: BTreeMap<String, String> = [
        ("TASK.md".to_owned(), "Do the task.\n".to_owned()),
        ("arti.json".to_owned(), link("arti.json")),
        ("lib/helper.sh".to_owned(), "echo help\n".to_owned()),
        ("run/run.sh".to_owned(), run_sh(COUNTS)),
        ("runs".to_owned(), link("runs")),
        ("state".to_owned(), link("state")),
    ]
    .into();
    assert_eq!(entries(&copy), expected);
    for dir in [
        lab.home().join("copies"),
        copy.parent().unwrap().to_path_buf(),
        copy.clone(),
        copy.join("run"),
        copy.join("lib"),
    ] {
        assert_eq!(mode(&dir), 0o700, "{}", dir.display());
    }
    assert_eq!(mode(&copy.join("lib/helper.sh")), 0o700);
    assert_eq!(mode(&copy.join("TASK.md")), 0o600);
    assert_eq!(lab.read("ws/agents/a/state/kept.txt"), "the agent's own");
}

/// The review's case: a file of the agent's folder swapped while a run
/// goes, and put back before the next look, changes nothing the run
/// executes; one changed between runs still stops the next start.
#[test]
fn a_file_swapped_while_a_run_goes_changes_nothing_the_run_executes() {
    let lab = Lab::new();
    let a = lab.agent(
        "a",
        NOTES,
        &format!("{COUNTS}\n{WAITS}\nsh step.sh > state/out"),
    );
    lab.file("ws/agents/a/step.sh", "echo as enabled\n");
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    until("the run", || lab.starts(&a).len() == 1);
    lab.file("ws/agents/a/step.sh", "echo swapped in\n");
    lab.file("ws/agents/a/state/release", "");
    service.wait_all();
    lab.file("ws/agents/a/step.sh", "echo as enabled\n");
    assert_eq!(lab.read("ws/agents/a/state/out"), "as enabled\n");
    assert_eq!(status_of(&lab, "a")["state"], "ready");

    // Changed between runs: the next start is stopped, and says so.
    lab.file("ws/agents/a/step.sh", "echo fixed\n");
    let done = service.tick(at(t0, 122));
    assert!(done.started.is_empty());
    assert_eq!(done.refused, vec![a.clone()]);
    let s = status_of(&lab, "a");
    assert_eq!(s["state"], "changed");
    assert_eq!(s["changes"], "step.sh changed");
    assert_eq!(lab.records(&a).len(), 1, "{s}");
    // Enabled again, its rhythm counts from its last start.
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    assert_eq!(service.tick(at(t0, 183)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.read("ws/agents/a/state/out"), "fixed\n");
}

#[test]
fn a_copy_not_as_it_was_made_starts_nothing_and_says_so_in_its_own_words() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    std::fs::write(lab.copy().join("TASK.md"), "Do something else.\n").unwrap();
    let done = service.tick(at(t0, 61));
    assert!(done.started.is_empty());
    assert_eq!(done.refused, vec![a.clone()]);
    assert!(lab.starts(&a).is_empty());
    let s = status_of(&lab, "a");
    assert_eq!(s["state"], "copy_changed");
    assert_eq!(s["changes"], "TASK.md changed");
    assert_eq!(s["lastRefusal"]["why"], "copy_changed");
    let note = s["lastRefusal"]["note"].as_str().unwrap();
    assert!(
        note.contains("the copy of this agent's folder it keeps to run")
            && note.contains("TASK.md changed")
            && note.contains("enable again"),
        "{note}"
    );
    let plain = ok(&lab.run(&["status"]));
    assert!(
        plain.contains(
            "the copy artidir-run keeps to run it is not as it was enabled (TASK.md changed)"
        ),
        "{plain}"
    );
    let root = lab.root.to_str().unwrap();
    assert!(!plain.contains(root), "{plain}");
    assert!(!lab.status().to_string().contains(root));
    // Recorded once, with no path.
    let records = lab.records(&a);
    assert_eq!(records.len(), 1);
    let record = lab.read(&format!("ws/agents/a/runs/{}", records[0]));
    assert!(
        record.contains("not as it was when the agent was enabled"),
        "{record}"
    );
    assert!(!record.contains(root), "{record}");
    assert_eq!(service.tick(at(t0, 122)).refused.len(), 1);
    assert_eq!(lab.records(&a).len(), 1);

    // Enabled again, a new copy is made, and it starts.
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    assert_eq!(lab.copies().len(), 1);
    let t1 = SystemTime::now();
    assert_eq!(service.tick(at(t1, 61)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1);
}

#[test]
fn a_link_of_the_copy_or_the_agents_own_folder_made_elsewhere_starts_nothing() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    let t0 = SystemTime::now();
    let mut service = lab.service();
    let elsewhere = lab.path("elsewhere");
    for (n, name) in ["state", "runs", "arti.json"].into_iter().enumerate() {
        ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
        let copy = lab.copy();
        std::fs::remove_file(copy.join(name)).unwrap();
        std::os::unix::fs::symlink(elsewhere.join(name), copy.join(name)).unwrap();
        let done = service.tick(at(t0, 61 * (n as u64 + 1)));
        assert!(done.started.is_empty(), "{name}");
        let s = status_of(&lab, "a");
        assert_eq!(s["state"], "copy_changed", "{name}");
        assert_eq!(
            s["changes"],
            format!("{name} is not the link artidir-run made")
        );
        // Gone altogether, the same.
        std::fs::remove_file(copy.join(name)).unwrap();
        assert_eq!(
            status_of(&lab, "a")["changes"],
            format!("{name} is not the link artidir-run made")
        );
    }
    assert!(lab.starts(&a).is_empty());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

    // The agent's own state/ or runs/ made a link: the folder changed,
    // and nothing is written through it.
    for (n, name) in ["state", "runs"].into_iter().enumerate() {
        std::fs::remove_dir_all(a.join("state")).ok();
        std::fs::remove_dir_all(a.join("runs")).ok();
        ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
        std::fs::remove_dir_all(a.join(name)).ok();
        let target = elsewhere.join(format!("own-{name}"));
        std::fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, a.join(name)).unwrap();
        let done = service.tick(at(t0, 1000 + 61 * n as u64));
        assert!(done.started.is_empty(), "{name}");
        let s = status_of(&lab, "a");
        assert_eq!(s["state"], "changed", "{name}");
        assert_eq!(s["changes"], format!("{name} is a symbolic link"));
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0, "{name}");
        std::fs::remove_file(a.join(name)).unwrap();
    }
    assert!(lab.starts(&a).is_empty());
}

#[test]
fn disable_and_enable_again_leave_only_the_listed_copy_and_the_agents_own_folders() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    service.wait_all();
    lab.file("ws/agents/a/runs/r.json", "{}");
    let first = lab.copy();
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let second = lab.copy();
    assert_ne!(first, second, "enabled again, the copy is replaced whole");
    assert!(!first.exists());
    // A copy the list does not name goes at the next enable or disable;
    // a name no copy could have is never touched.
    let stray = lab.home().join("copies/00ff/a");
    std::fs::create_dir_all(&stray).unwrap();
    std::os::unix::fs::symlink(a.join("state"), stray.join("state")).unwrap();
    lab.file("companion/copies/notes.txt", "mine");
    lab.agent("b", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/b"]));
    assert!(!stray.exists());
    assert_eq!(lab.read("companion/copies/notes.txt"), "mine");
    assert_eq!(lab.copies().len(), 2);
    ok(&lab.run(&["disable", "ws/agents/a"]));
    ok(&lab.run(&["disable", "b"]));
    assert!(lab.copies().is_empty());
    // The agent's own folders, and what they hold, stay.
    assert_eq!(lab.starts(&a).len(), 1);
    assert_eq!(lab.read("ws/agents/a/runs/r.json"), "{}");
}

#[test]
fn a_file_made_executable_after_enable_is_a_change_the_copy_would_not_carry() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, &format!("{COUNTS}\n./tool"));
    lab.file("ws/agents/a/tool", "#!/bin/sh\necho tool >> state/out\n");
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    // The user fixes "Permission denied": the copy enabled would still
    // refuse to run it, so nothing starts until it is enabled again.
    std::fs::set_permissions(a.join("tool"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert!(service.tick(at(t0, 61)).started.is_empty());
    let s = status_of(&lab, "a");
    assert_eq!(s["state"], "changed");
    assert_eq!(s["changes"], "tool changed");
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t1 = SystemTime::now();
    assert_eq!(service.tick(at(t1, 61)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.read("ws/agents/a/state/out"), "tool\n");
    let copy = lab.copy();
    assert_eq!(
        std::fs::metadata(copy.join("tool"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
}

#[test]
fn a_name_the_copy_links_taken_at_the_folders_top_is_refused_in_words() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    // A file where the agent's own folder goes, and names that differ
    // from the links' only in case, as a home that ignores case has them.
    for taken in ["state", "Runs/notes.md", "STATE/notes.md"] {
        lab.file(&format!("ws/agents/a/{taken}"), "mine\n");
        let out = lab.run(&["enable", "ws/agents/a"]);
        let name = taken.split('/').next().unwrap();
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        assert!(
            text(&out.stderr).contains(&format!(
                "{name} takes a name its copy gives the link to the agent's own"
            )),
            "{}",
            text(&out.stderr)
        );
        assert!(lab.copies().is_empty());
        assert!(lab.read("ws/agents/a/arti.json").contains("by hand"));
        let path = a.join(name);
        if path.is_dir() {
            std::fs::remove_dir_all(path).unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
    }
    // Nor a name one line end could make two in the digest.
    lab.file("ws/agents/a/run/x\ny", "");
    let out = lab.run(&["enable", "ws/agents/a"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("a name in run holds a control character: rename it"),
        "{}",
        text(&out.stderr)
    );
    std::fs::remove_file(a.join("run/x\ny")).unwrap();
    // Nor a hidden folder, which artidir reads no card in (spec/format.md),
    // the name of the file beside each copy a run holds among them, in any
    // case: its copy never meets the hold.
    for name in [".held", ".Held", ".agent"] {
        lab.agent(name, NOTES, COUNTS);
        let out = lab.run(&["enable", &format!("ws/agents/{name}")]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        assert!(
            text(&out.stderr).contains(
                "its name begins with a dot, and artidir reads no hidden folder: rename it"
            ),
            "{}",
            text(&out.stderr)
        );
        assert!(lab.copies().is_empty());
        assert!(
            lab.read(&format!("ws/agents/{name}/arti.json"))
                .contains("by hand")
        );
        std::fs::remove_dir_all(lab.ws(&format!("agents/{name}"))).unwrap();
    }
    // Nor is one enabled while the companion's copies cannot be kept.
    assert_eq!(lab.home(), lab.path("companion"));
    let _ = std::fs::remove_dir(lab.path("companion/copies"));
    lab.file("companion/copies", "mine\n");
    let out = lab.run(&["enable", "ws/agents/a"]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("nothing was enabled"));
    assert_eq!(lab.read("companion/copies"), "mine\n");
    assert!(lab.read("ws/agents/a/arti.json").contains("by hand"));
    std::fs::remove_file(lab.path("companion/copies")).unwrap();
    ok(&lab.run(&["enable", "ws/agents/a"]));
    lab.copy();
}

#[test]
fn a_copy_a_run_still_reads_stays_until_the_run_ends() {
    let lab = Lab::new();
    let a = lab.agent(
        "a",
        NOTES,
        &format!("{COUNTS}\n{WAITS}\ncat TASK.md > state/out"),
    );
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    until("the run", || lab.starts(&a).len() == 1);
    let copy = lab.copy();
    // Disabled while its run goes: neither disable nor the service
    // removes the copy the run holds.
    ok(&lab.run(&["disable", "ws/agents/a"]));
    assert!(copy.exists(), "the run still reads it");
    assert!(service.tick(at(t0, 62)).started.is_empty());
    assert!(copy.exists(), "the run still reads it");
    lab.file("ws/agents/a/state/release", "");
    service.wait_all();
    assert_eq!(lab.read("ws/agents/a/state/out"), "Do the task.\n");
    service.tick(at(t0, 63));
    assert!(lab.copies().is_empty());
}

#[test]
fn a_copy_a_run_holds_stays_though_the_service_that_started_it_ended() {
    let lab = Lab::new();
    let a = lab.agent(
        "a",
        NOTES,
        &format!("{COUNTS}\n{WAITS}\ncat TASK.md > state/out"),
    );
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    until("the run", || lab.starts(&a).len() == 1);
    let first = lab.copy();
    // The service ends and its run goes on, as launchd and systemd leave
    // it: the commands, and a service that knows nothing of the run,
    // leave its copy.
    drop(service);
    ok(&lab.run(&["disable", "ws/agents/a"]));
    assert!(first.exists(), "the run still reads it");
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let mut service = lab.service();
    service.tick(at(t0, 62));
    assert!(first.exists(), "the run still reads it");
    let second: Vec<_> = lab.copies().into_iter().filter(|c| *c != first).collect();
    assert_eq!(second.len(), 1, "{second:?}");
    lab.file("ws/agents/a/state/release", "");
    service.wait_all();
    // Once it ends, nothing holds its copy, and the copy goes.
    let id = second[0]
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let keep = BTreeSet::from([id]);
    until("the first copy to go", || {
        kept::sweep(&lab.home(), &keep);
        !first.exists()
    });
    assert_eq!(lab.read("ws/agents/a/state/out"), "Do the task.\n");
    assert_eq!(lab.copies(), second);
}

#[test]
fn status_says_a_run_goes_while_its_copy_is_held_and_no_longer() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, &format!("{COUNTS}\n{WAITS}"));
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    assert_eq!(status_of(&lab, "a")["running"], false);
    let t0 = SystemTime::now();
    let mut service = lab.service();
    assert_eq!(service.tick(at(t0, 61)).started.len(), 1);
    until("the run", || lab.starts(&a).len() == 1);
    assert_eq!(status_of(&lab, "a")["running"], true);
    // The service ends and its run goes on: the run still holds its copy.
    drop(service);
    assert_eq!(status_of(&lab, "a")["running"], true);
    // Once the run ends, nothing holds it, though no service saw it end.
    lab.file("ws/agents/a/state/release", "");
    until("status to say the run ended", || {
        status_of(&lab, "a")["running"] == false
    });
}

#[test]
fn an_agent_enabled_with_no_copy_starts_nothing_until_it_is_enabled_again() {
    let lab = Lab::new();
    let a = lab.agent("a", NOTES, COUNTS);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    // As an entry listed before the companion kept copies.
    std::fs::remove_dir_all(lab.copy().parent().unwrap()).unwrap();
    let t0 = SystemTime::now();
    let mut service = lab.service();
    let done = service.tick(at(t0, 61));
    assert!(done.started.is_empty());
    let s = status_of(&lab, "a");
    assert_eq!(s["state"], "copy_changed");
    assert_eq!(s["changes"], "artidir-run keeps no copy of it");
    assert_eq!(lab.records(&a).len(), 1);
    ok(&lab.run(&["enable", "ws/agents/a", "--every", "PT1M"]));
    let t1 = SystemTime::now();
    assert_eq!(service.tick(at(t1, 61)).started.len(), 1);
    service.wait_all();
    assert_eq!(lab.starts(&a).len(), 1);
}
