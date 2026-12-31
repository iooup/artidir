//! The script importer: `examples/create-agent/reading-import`, its
//! template filled, run as `run/run.sh` and `launchd` run it, and its
//! schedule.

use super::common::{repo, text};
use super::{
    CREATED, TEMPLATES, copy_dir, json_file, kept_copy, outside_state, run_sh, scratch, shelves,
};
use serde_json::{Value, json};
use std::path::PathBuf;

const IMPORTER: &str = ".agents/skills/artidir/examples/create-agent/reading-import";

/// The worked example is the template with its blanks filled: the same
/// record writer, the same runner but its last line, and an importer that
/// differs only where the template says to write.
#[test]
fn the_importer_example_is_its_template_filled() {
    let read = |path: &str| std::fs::read_to_string(repo().join(path)).unwrap();
    assert_eq!(
        read(&format!("{IMPORTER}/record.py")),
        read(&format!("{TEMPLATES}/record.py")),
        "one record writer"
    );
    assert_eq!(
        read(&format!("{IMPORTER}/run/run.sh")),
        read(&format!("{TEMPLATES}/run/run.sh")).replace("{{COMMAND}}", "python3 importer.py"),
        "one runner"
    );
    let template = read(&format!("{TEMPLATES}/script-importer/importer.py"));
    let example = read(&format!("{IMPORTER}/importer.py"));
    let tail = |text: &str| text[text.find("def main():").unwrap()..].to_owned();
    assert_eq!(
        tail(&example),
        tail(&template),
        "the template's own part is kept"
    );
    for (folder, file) in [
        (IMPORTER, "arti.json"),
        (IMPORTER, "TASK.md"),
        (IMPORTER, "importer.py"),
    ] {
        assert!(
            !read(&format!("{folder}/{file}")).contains("{{"),
            "{file} is filled"
        );
    }
}

/// What lands for the importer lands in its `state/inbox/`, which
/// artidir-run's digest leaves out with the rest of `state/` (decision 51):
/// the file put there, and the run that takes it, leave every other
/// file of its folder as it was, so an importer the companion runs stays
/// as the user enabled it.
#[test]
fn what_lands_for_the_importer_leaves_the_rest_of_its_folder_as_it_was() {
    let s = scratch();
    copy_dir(&repo().join(CREATED), &s.0.join("ws/apps/reading"));
    let agent = s.0.join("ws/agents/reading-import");
    copy_dir(&repo().join(IMPORTER), &agent);
    let task = std::fs::read_to_string(agent.join("TASK.md")).unwrap();
    assert!(task.contains("put in `state/inbox/`"), "{task}");
    let outside = || outside_state(&agent);
    let before = outside();
    std::fs::write(agent.join("state/inbox/2026-11-books.csv"), "title\nDune\n").unwrap();
    assert_eq!(outside(), before, "what landed is outside state/");
    let copy = kept_copy(&s, &agent);
    let run = run_sh(&copy, &agent)
        .env("ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(0), "{}", text(&run.stderr));
    assert!(agent.join("state/done/2026-11-books.csv").is_file());
    assert_eq!(outside(), before, "the run wrote outside state/ and runs/");
    assert_eq!(
        outside_state(&copy),
        before,
        "the run wrote in its kept copy"
    );
}

/// The importer runs once, as `run/run.sh` runs it: it adds the inbox's
/// books to the reading list the create-app task made, through artidir,
/// moves the input to state/done, and records its run; a second run finds
/// nothing new and says so. Its folder checks clean.
#[test]
fn the_importer_example_runs_once_and_records_its_run() {
    let s = scratch();
    copy_dir(&repo().join(CREATED), &s.0.join("ws/apps/reading"));
    let agent = s.0.join("ws/agents/reading-import");
    copy_dir(&repo().join(IMPORTER), &agent);
    let copy = kept_copy(&s, &agent);
    let run = || {
        run_sh(&copy, &agent)
            .env("ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
            .env("ARTIDIR_STATE_DIR", s.0.join("state"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
            .output()
            .unwrap()
    };
    let first = run();
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    let board = json_file(&s.0.join("ws/apps/reading/data/board.json"));
    let to_read: Vec<Value> = shelves(&board)
        .into_iter()
        .find(|(id, _)| id == "to-read")
        .map(|(_, cards)| cards)
        .unwrap();
    let titles: Vec<&str> = to_read
        .iter()
        .map(|c| c["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            "The Remains of the Day",
            "موسم الهجرة إلى الشمال",
            "Middlemarch"
        ]
    );
    assert!(agent.join("state/done/2026-10-books.csv").is_file());
    assert!(!agent.join("state/inbox/2026-10-books.csv").exists());
    assert!(!agent.join("state/lock").exists(), "the lock is freed");
    let records: Vec<String> = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert!(
        records
            .iter()
            .any(|r| r.contains(r#""by":"reading-import""#)),
        "history names the agent by its folder: {records:?}"
    );

    let second = run();
    assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr));
    let mut runs: Vec<String> = std::fs::read_dir(agent.join("runs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    runs.sort();
    assert_eq!(runs.len(), 2, "{runs:?}");
    let name = regex_like_record_name;
    assert!(runs.iter().all(|r| name(r)), "{runs:?}");
    let record = |n: &str| json_file(&agent.join("runs").join(n));
    let (first, second) = (record(&runs[0]), record(&runs[1]));
    for r in [&first, &second] {
        assert_eq!(r["version"], 1);
        assert_eq!(r["outcome"], "ok");
        assert_eq!(r["job"], "import");
        assert!(r["start"].as_str().unwrap() <= r["end"].as_str().unwrap());
    }
    assert_eq!(first["note"], "3 added from 1 file");
    assert_eq!(second["note"], "Nothing new in the inbox");

    let check = s.artidir(
        &["check", "agents/reading-import", "--strict", "--json"],
        "",
    );
    assert_eq!(check.status.code(), Some(0), "{}", text(&check.stdout));
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(
        report["summary"],
        json!({ "errors": 0, "warnings": 0, "advisories": 0 })
    );
}

/// As `launchd` runs it, with nothing of a shell's environment: the runner
/// finds by itself the `artidir` the app links into `~/.local/bin`, and the
/// agent's Python leaves no bytecode cache beside its card, in a folder
/// artidir shows.
#[test]
fn the_importer_example_runs_as_launchd_runs_it() {
    let s = scratch();
    copy_dir(&repo().join(CREATED), &s.0.join("ws/apps/reading"));
    let agent = s.0.join("ws/agents/reading-import");
    copy_dir(&repo().join(IMPORTER), &agent);
    let home = s.0.join("home");
    std::fs::create_dir_all(home.join(".local/bin")).unwrap();
    std::os::unix::fs::symlink(
        env!("CARGO_BIN_EXE_artidir"),
        home.join(".local/bin/artidir"),
    )
    .unwrap();
    let out = std::process::Command::new("/bin/sh")
        .arg(agent.join("run/run.sh"))
        .env_clear()
        .env("HOME", &home)
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let runs: Vec<PathBuf> = std::fs::read_dir(agent.join("runs"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let record = json_file(&runs[0]);
    assert_eq!(record["outcome"], "ok", "{record}");
    assert_eq!(record["note"], "3 added from 1 file");
    assert!(
        !agent.join("__pycache__").exists(),
        "no bytecode cache beside the card"
    );
}

/// A run record's name: its start in UTC, `YYYYMMDDTHHMMSSZ`, then words,
/// then `.json`.
fn regex_like_record_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 21
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'T'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'Z'
        && name.ends_with(".json")
}

/// The schedule, once its blanks are filled, is a property list launchd
/// reads; and a folder that keeps a key gets `check`'s warning.
#[test]
fn the_schedule_renders_and_a_kept_key_is_warned_of() {
    let plist = std::fs::read_to_string(repo().join(TEMPLATES).join("run/launchd.plist"))
        .unwrap()
        .replace("{{LABEL}}", "com.artidir.agent.reading-import")
        .replace("{{AGENT_DIR}}", "/opt/example/agents/reading-import")
        .replace("{{SECONDS}}", "3600");
    assert!(!plist.contains("{{"));
    if cfg!(target_os = "macos") {
        let s = scratch();
        s.file("launchd.plist", &plist);
        let lint = std::process::Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(s.0.join("launchd.plist"))
            .output()
            .unwrap();
        assert_eq!(lint.status.code(), Some(0), "{}", text(&lint.stdout));
    }

    let s = scratch();
    copy_dir(
        &repo().join(IMPORTER),
        &s.0.join("ws/agents/reading-import"),
    );
    s.file(
        "ws/agents/reading-import/state/keys.txt",
        "token: ghp_abcdefghijklmnopqrstuvwxyz0123456789\n",
    );
    let check = s.artidir(&["check", "agents/reading-import", "--json"], "");
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    let issues = &report["results"][0]["artifacts"][0]["issues"];
    assert_eq!(
        issues,
        &json!([{ "code": "credential_like_text", "severity": "warning" }]),
        "{report}"
    );
}
