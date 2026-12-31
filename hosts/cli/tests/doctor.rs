//! `artidir doctor` end to end (`spec/cli.md` §2.1), with its reports pinned
//! by goldens in `hosts/cli/testdata/golden/`. The watcher's section says
//! what this machine has, so the goldens hold a placeholder for it.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use serde_json::{Value, json};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

mod common;

use common::{Scratch, text};

/// A scratch folder for machine state, a workspace, and more.
impl Scratch {
    /// Sets when the file or folder at `rel` last changed:
    /// 2026-01-02T03:04:05Z.
    fn touch(&self, rel: &str) {
        let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_323_045);
        std::fs::File::open(self.0.join(rel))
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    fn doctor(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_artidir"))
            .arg("doctor")
            .args(args)
            .env("ARTIDIR_STATE_DIR", self.0.join("state"))
            .env("ARTIDIR_WORKSPACE", self.0.join("default"))
            .env("HOME", self.0.join("home"))
            .output()
            .unwrap()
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

/// Checks the watcher's section as this machine has it; says whether the
/// kernel's limits drew an issue here.
fn check_this_machine(report: &Value) -> bool {
    let watch = &report["watch"];
    assert_eq!(watch["maxPaths"], 1024);
    if cfg!(target_os = "macos") {
        assert_eq!(
            *watch,
            json!({ "backend": "fsevents", "recursive": true, "maxPaths": 1024 })
        );
    } else {
        assert_eq!(watch["backend"], "inotify");
        assert_eq!(watch["recursive"], false);
    }
    report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["at"].as_str().unwrap().starts_with("/watch"))
}

/// The JSON report as printed, with a placeholder for the watcher's
/// section and the version.
fn json_without_this_machine(report: &str) -> String {
    let watch = regex::Regex::new(r#"(?s)"watch": \{.*?\n  \}"#).unwrap();
    watch
        .replace(report, r#""watch": "[this machine's watcher]""#)
        .replace(env!("CARGO_PKG_VERSION"), "VERSION")
}

fn text_without_this_machine(report: &str) -> String {
    report
        .lines()
        .map(|line| {
            if line.starts_with("watching: ") {
                "watching: [this machine's watcher]"
            } else {
                line
            }
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

#[test]
fn doctor_lists_what_interrupted_writes_left_and_the_sources_out_of_reach() {
    let s = Scratch::empty("doctor");
    // The workspace: a temporary file in an app's data, a staged app folder,
    // one among the settings; one in .git and one reached only through a
    // symlink are not artidir's to report.
    s.file("ws/apps/w/app.html", "<p>w</p>");
    s.file(
        "ws/apps/w/data/.artidir-tmp-00000000000000aa",
        "twelve bytes",
    );
    s.file(
        "ws/apps/.artidir-tmp-00000000000000bb/app.html",
        "ten bytes!",
    );
    s.file(
        "ws/apps/.artidir-tmp-00000000000000bb/data/x.json",
        "fourteen bytes",
    );
    s.file("ws/.artidir/preferences.json", "{ \"version\": 1 }\n");
    s.file("ws/.artidir/.artidir-tmp-00000000000000cc", "five!");
    s.file("ws/.git/.artidir-tmp-00000000000000dd", "not artidir's");
    s.file("outside/.artidir-tmp-00000000000000ee", "outside");
    std::os::unix::fs::symlink("../../outside", s.0.join("ws/apps/out")).unwrap();
    // Folders whose entry is a link artidir does not follow: one out of
    // the workspace, and a mounted folder's top whose entry reaches
    // nothing.
    s.file("ws/apps/linked/inbox/a.md", "a");
    std::os::unix::fs::symlink(
        "../../../outside/page.html",
        s.0.join("ws/apps/linked/app.html"),
    )
    .unwrap();
    s.file("books/b.md", "b");
    std::os::unix::fs::symlink("missing.html", s.0.join("books/app.html")).unwrap();
    // Where agents read skills: a copy artidir made from another version,
    // and a link artidir did not make.
    s.file("home/.agents/skills/artidir/SKILL.md", "# artidir\n");
    s.file(
        "home/.agents/skills/artidir/artidir-skill.json",
        "{ \"skill\": \"artidir\", \"digest\": \"sha256:0000\" }\n",
    );
    s.file("home/elsewhere/SKILL.md", "# elsewhere\n");
    std::fs::create_dir_all(s.0.join("home/.claude/skills")).unwrap();
    std::os::unix::fs::symlink("../../elsewhere", s.0.join("home/.claude/skills/artidir")).unwrap();
    let root = |rel: &str| s.0.join(rel).to_string_lossy().into_owned();
    s.file(
        "state/sources.json",
        &json!({
            "version": 1,
            "main": root("ws"),
            "sources": [
                { "id": "books", "root": root("books") },
                { "id": "gone", "root": root("gone") }
            ]
        })
        .to_string(),
    );
    s.file("state/.artidir-tmp-0000000000000011", "abc");
    for rel in [
        "ws/apps/w/data/.artidir-tmp-00000000000000aa",
        "ws/apps/.artidir-tmp-00000000000000bb",
        "ws/.artidir/.artidir-tmp-00000000000000cc",
        "state/.artidir-tmp-0000000000000011",
    ] {
        s.touch(rel);
    }

    let before = s.tree();
    let json = s.doctor(&["--json"]);
    let human = s.doctor(&[]);
    assert_eq!(s.tree(), before, "doctor writes nothing");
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
    let low = check_this_machine(&report);
    let temporary: Vec<(&str, &str)> = report["sources"][0]["temporary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["folder"].as_str().unwrap(), t["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        temporary,
        [
            (".artidir", "file"),
            ("apps", "folder"),
            ("apps/w/data", "file")
        ],
        "not in .git, and not through a symlink"
    );
    assert_eq!(report["sources"][0]["entryLinks"], json!(["apps/linked"]));
    assert_eq!(report["sources"][1]["entryLinks"], json!(["."]));
    assert_eq!(report["sources"][2]["available"], false);
    if low {
        // This machine's inotify limits drew an issue of their own, which
        // the goldens do not hold.
        return;
    }
    golden(
        "doctor.json",
        &json_without_this_machine(&text(&json.stdout)),
    );
    golden(
        "doctor.txt",
        &text_without_this_machine(&text(&human.stdout)),
    );
}

#[test]
fn doctor_where_artidir_never_ran_makes_nothing_and_says_so() {
    let s = Scratch::empty("doctor");
    let json = s.doctor(&["--json"]);
    let human = s.doctor(&[]);
    assert_eq!(json.status.code(), Some(0), "{}", text(&json.stderr));
    assert_eq!(human.status.code(), Some(0));
    assert!(
        !s.0.join("state").exists() && !s.0.join("default").exists(),
        "neither machine state nor the workspace is made"
    );
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    let low = check_this_machine(&report);
    assert_eq!(report["state"], json!({ "present": false }));
    assert_eq!(
        report["sources"],
        json!([{ "id": "main", "kind": "main", "available": false }])
    );
    if !low {
        golden(
            "doctor-fresh.txt",
            &text_without_this_machine(&text(&human.stdout)),
        );
    }
    let usage = s.doctor(&["--strict"]);
    assert_eq!(usage.status.code(), Some(2), "no such flag");
}

#[test]
fn doctor_text_shows_each_name_on_its_line_with_nothing_a_terminal_acts_on() {
    // A leftover's name is whatever is on disk: here one that would set the
    // terminal's title and forge a line of the report, in a folder whose
    // name clears the screen and reverses what follows it.
    let s = Scratch::empty("doctor");
    let name = ".artidir-tmp-\u{1b}]0;pwned\u{7}\nsources:\n  evil";
    let folder = "odd\u{1b}[2J\u{202e}txt";
    s.file(&format!("default/{folder}/{name}"), "x");
    let human = s.doctor(&[]);
    assert_eq!(human.status.code(), Some(0), "{}", text(&human.stderr));
    let out = text(&human.stdout);
    assert!(
        !out.chars()
            .any(|c| (c.is_control() && c != '\n') || c == '\u{202e}'),
        "{out:?}"
    );
    assert_eq!(
        out.lines().filter(|l| l.starts_with("sources:")).count(),
        1,
        "no forged section: {out}"
    );
    assert!(
        out.contains(
            r"  main  odd\u{1b}[2J\u{202e}txt/.artidir-tmp-\u{1b}]0;pwned\u{7}\nsources:\n  evil  file  1 byte"
        ),
        "{out}"
    );

    // JSON carries the names exactly.
    let json = s.doctor(&["--json"]);
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    let left = &report["sources"][0]["temporary"][0];
    assert_eq!(left["folder"], folder);
    assert_eq!(left["name"], name);
}

#[test]
fn doctor_names_at_most_entry_links_max_folders_of_a_source_and_counts_the_rest() {
    let s = Scratch::empty("doctor");
    for i in 0..34 {
        s.file(&format!("default/apps/a{i:02}/inbox/a.md"), "a");
        std::os::unix::fs::symlink(
            "missing.html",
            s.0.join(format!("default/apps/a{i:02}/app.html")),
        )
        .unwrap();
    }
    let json = s.doctor(&["--json"]);
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    let main = &report["sources"][0];
    assert_eq!(main["entryLinks"].as_array().unwrap().len(), 32);
    assert_eq!(main["entryLinks"][31], "apps/a31");
    assert_eq!(main["entryLinksMore"], 2);
    let human = text(&s.doctor(&[]).stdout);
    assert!(
        human.contains("\n  main  apps/a31\n  main  and 2 more\n"),
        "{human}"
    );
}

/// A machine-state folder that may be read but not searched, mode 0600,
/// stops every command that starts a core: the folder cannot be opened,
/// exit 3, with the hint that says where machine state is. `doctor`, on
/// the same folder, says so with `state_unopened`, the start's hint, and
/// the start's words, and claims nothing in the folder the start never
/// reaches (`spec/cli.md` §2.1).
#[test]
fn a_machine_state_folder_that_cannot_be_opened_stops_a_start_as_doctor_says() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::workspace();
    let home = s.0.join("home");
    let vars = [("HOME", home.to_str().unwrap())];
    let first = s.artidir_with(&["get", "main:notes.md", "--json"], "", &vars);
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    let state = s.0.join("state");
    let mode = |mode| {
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o600);
    if std::fs::write(state.join("probe"), "x").is_ok() {
        mode(0o755);
        eprintln!("skip: this process searches a folder whose permissions were taken away");
        return;
    }
    let got = s.artidir_with(&["get", "main:notes.md"], "", &vars);
    let json = s.artidir_with(&["get", "main:notes.md", "--json"], "", &vars);
    let doctor = s.artidir_with(&["doctor", "--json"], "", &vars);
    let shown = s.artidir_with(&["doctor"], "", &vars);
    mode(0o755);

    let words = "the machine-state folder cannot be opened";
    assert_eq!(got.status.code(), Some(3), "{}", text(&got.stderr));
    assert!(text(&got.stderr).contains(words), "{}", text(&got.stderr));
    assert_eq!(json.status.code(), Some(3));
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(
        json["error"],
        json!({
            "reason": "internal",
            "hint": "Machine state is the platform's folder unless ARTIDIR_STATE_DIR names another, and the workspace is ~/ArtidirSpace unless ARTIDIR_WORKSPACE names another."
        })
    );

    assert_eq!(doctor.status.code(), Some(0), "{}", text(&doctor.stderr));
    let report: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert_eq!(report["state"], json!({ "present": true }), "{report}");
    let at_state: Vec<&Value> = report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["at"] == "/state")
        .collect();
    assert_eq!(
        at_state,
        [
            &json!({ "code": "state_unopened", "severity": "error", "at": "/state", "hint": json["error"]["hint"] })
        ],
        "the start's stop with its hint, and nothing it never reaches: {report}"
    );
    assert_eq!(report["summary"]["errors"], 1, "{report}");
    assert_eq!(shown.status.code(), Some(0), "{}", text(&shown.stderr));
    let shown = text(&shown.stdout);
    assert!(
        shown.starts_with(&format!("machine state: present\n  {words}\n")),
        "{shown}"
    );
    assert!(
        shown.contains("  error    state_unopened  /state\n"),
        "{shown}"
    );
}
