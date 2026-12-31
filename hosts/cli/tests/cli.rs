//! The `artidir` verbs end to end (`spec/cli.md`), with reports pinned by
//! goldens in `hosts/cli/testdata/golden/`.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{Scratch, artidir_in_repo, finished, repo, text};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Output, Stdio};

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
fn check_over_the_fixture_tree_produces_the_expected_report() {
    let json = artidir_in_repo(&["check", "conformance/fixtures/basic", "--json"]);
    assert_eq!(json.status.code(), Some(0), "{}", text(&json.stderr));
    let report = text(&json.stdout).replace(env!("CARGO_PKG_VERSION"), "VERSION");
    assert!(!report.contains(&repo().display().to_string()), "path-free");
    golden("check-basic.json", &report);
    let parsed: Value = serde_json::from_str(&report).unwrap();
    assert_eq!(parsed["reportVersion"], 1);
    let human = artidir_in_repo(&["check", "conformance/fixtures/basic"]);
    golden("check-basic.txt", &text(&human.stdout));
    let strict = artidir_in_repo(&["check", "conformance/fixtures/basic", "--strict"]);
    assert_eq!(strict.status.code(), Some(1), "errors fail --strict");
    let clean = artidir_in_repo(&["check", "conformance/fixtures/basic/apps/tasks", "--strict"]);
    assert_eq!(clean.status.code(), Some(0), "{}", text(&clean.stdout));
    let absolute = repo().join("conformance/fixtures/basic/apps/journal");
    let outside = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["check", "--json"])
        .arg(&absolute)
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    let parsed: Value = serde_json::from_slice(&outside.stdout).unwrap();
    assert_eq!(parsed["results"][0]["root"], "journal", "never absolute");
    let missing = artidir_in_repo(&["check", "no/such/folder"]);
    assert_eq!(missing.status.code(), Some(2));
}

#[test]
fn check_text_shows_a_folder_name_with_nothing_a_terminal_acts_on() {
    // A rel may hold a C1 control or a bidirectional override, which a Ref
    // allows (`spec/format.md` §5) and a terminal acts on.
    let s = Scratch::workspace();
    let odd = "odd\u{202e}txt\u{9b}31m";
    std::fs::create_dir_all(s.0.join("ws/apps").join(odd)).unwrap();
    std::fs::write(s.0.join("ws/apps").join(odd).join("app.html"), "<p>").unwrap();
    let checked = s.artidir(&["check", "apps"], "");
    assert_eq!(checked.status.code(), Some(0), "{}", text(&checked.stderr));
    let out = text(&checked.stdout);
    assert!(
        !out.chars()
            .any(|c| (c.is_control() && c != '\n') || c == '\u{202e}'),
        "{out:?}"
    );
    assert!(
        out.contains("apps/odd\\u{202e}txt\\u{9b}31m  app  manifest absent\n"),
        "{out}"
    );
    let json = s.artidir(&["check", "apps", "--json"], "");
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    let rels: Vec<&str> = report["results"][0]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["rel"].as_str().unwrap())
        .collect();
    assert!(rels.contains(&odd), "JSON is exact: {rels:?}");
}

#[test]
fn the_contract_prints_as_markdown_or_json_without_any_source() {
    let json = artidir_in_repo(&["contract", "--json"]);
    assert_eq!(json.status.code(), Some(0));
    let contract: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(contract["apiVersion"], 1);
    assert!(contract["icons"].as_array().unwrap().len() <= 64);
    let markdown = artidir_in_repo(&["contract", "--all"]);
    let markdown = text(&markdown.stdout);
    assert!(markdown.starts_with("<!-- artidir contract: API 1, format 2, bridge 2 -->"));
    assert!(
        markdown.contains("## Three rules") && markdown.contains("| `ReadMaxBytes` | 52428800 |")
    );
    golden("contract.md", &markdown);
    // The version and the build identity, by the verb or the flag.
    let version = artidir_in_repo(&["version"]);
    let line = format!("artidir {}\n", artidir_core::report::BUILD.line());
    assert_eq!(text(&version.stdout), line);
    assert!(line.starts_with(&format!("artidir {} (", env!("CARGO_PKG_VERSION"))));
    assert_eq!(text(&artidir_in_repo(&["--version"]).stdout), line);
    let usage = artidir_in_repo(&["no-such-verb"]);
    assert_eq!(usage.status.code(), Some(2));
}

/// `put` replaces with `--base` or creates with `--create`: given neither,
/// its usage error names both, and given both, it refuses the pair; it
/// writes nothing either way.
#[test]
fn put_without_base_or_create_names_both() {
    let s = Scratch::workspace();
    let target = "main:apps/w/data/board.json";
    let before = s.artidir(&["get", target, "--json"], "");
    assert_eq!(before.status.code(), Some(0), "{}", text(&before.stderr));
    let neither = s.artidir(&["put", target], "{}");
    assert_eq!(neither.status.code(), Some(2));
    let said = text(&neither.stderr);
    let usage = said
        .lines()
        .find(|line| line.starts_with("Usage: artidir put "))
        .unwrap_or_else(|| panic!("{said}"));
    assert!(
        usage.contains("--base <REVISION>") && usage.contains("--create"),
        "{said}"
    );
    let both = s.artidir(&["put", target, "--base", "sha256:00", "--create"], "{}");
    assert_eq!(both.status.code(), Some(2), "{}", text(&both.stderr));
    let after = s.artidir(&["get", target, "--json"], "");
    assert_eq!(before.stdout, after.stdout, "nothing written");
}

/// `artidir delete` removes a file inside an app's `data/` with the
/// revision it read, as the name and run it declares, which history keeps:
/// a stale revision is `conflict`, a file outside `data/` is refused with
/// the step that says why, and without `--base` it is a usage error. It
/// writes nothing it refuses (`spec/cli.md` §1).
#[test]
fn delete_removes_a_data_file_with_its_revision_and_history_keeps_it() {
    let s = Scratch::workspace();
    let board = "main:apps/w/data/board.json";
    let revision = |target: &str| {
        let got = s.artidir(&["get", target, "--json"], "");
        let got: Value = serde_json::from_slice(&got.stdout).unwrap();
        got["revision"].as_str().unwrap().to_owned()
    };
    let base = revision(board);
    let stale = format!("sha256:{}", "0".repeat(64));

    let refused = s.artidir(&["delete", board, "--base", &stale], "");
    assert_eq!(refused.status.code(), Some(1));
    let said = text(&refused.stderr);
    let lines: Vec<&str> = said.lines().collect();
    assert!(lines[0].starts_with("artidir delete: conflict"), "{said}");
    assert!(lines[1].starts_with("hint: "), "{said}");
    assert!(lines[1].contains("--base"), "{said}");
    assert_eq!(revision(board), base, "nothing deleted");

    let deleted = s.artidir(
        &[
            "delete",
            board,
            "--base",
            &base,
            "--by",
            "inbox-agent",
            "--run",
            "run-7",
            "--json",
        ],
        "",
    );
    assert_eq!(deleted.status.code(), Some(0), "{}", text(&deleted.stderr));
    let report: Value = serde_json::from_slice(&deleted.stdout).unwrap();
    assert_eq!(report, json!({"reportVersion": 1, "ref": board}));
    assert!(!s.0.join("ws/apps/w/data/board.json").exists());
    let history = as_shell(&s, &[("history.list", json!({"ref": board}))]);
    let newest = &history[0]["result"]["entries"][0];
    assert_eq!(newest["op"], "delete", "{history:?}");
    assert_eq!(newest["principal"], "cli");
    assert_eq!(newest["by"], "inbox-agent");
    assert_eq!(newest["run"], "run-7");
    assert_eq!(newest["available"], true, "its bytes are kept");
    let undone = as_shell(&s, &[("history.undo", json!({"run": "run-7"}))]);
    assert!(undone[0]["error"].is_null(), "{undone:?}");
    assert_eq!(revision(board), base, "an undo of the run brings it back");

    let page = "main:apps/w/app.html";
    let page_base = revision(page);
    let outside = s.artidir(&["delete", page, "--base", &page_base], "");
    assert_eq!(outside.status.code(), Some(1));
    let said = text(&outside.stderr);
    assert!(said.starts_with("artidir delete: forbidden"), "{said}");
    assert!(
        said.contains("\nhint: artidir delete removes only a file inside an app's data/"),
        "{said}"
    );
    assert!(s.0.join("ws/apps/w/app.html").exists(), "never the page");

    s.file("ws/apps/w/data/note.md", "x");
    let unguarded = s.artidir(&["delete", "main:apps/w/data/note.md"], "");
    assert_eq!(unguarded.status.code(), Some(2), "a delete needs --base");
    assert!(s.0.join("ws/apps/w/data/note.md").exists());
}

/// Without `--json`, a refusal says the next step too: the hint `--json`
/// gives, on a line of its own after the reason; one with no next step is
/// the reason's line alone (`spec/cli.md` §2.2).
#[test]
fn a_refusal_in_text_names_the_next_step_on_a_line_of_its_own() {
    let s = Scratch::workspace();
    let base = {
        let got = s.artidir(&["get", "main:apps/w/data/board.json", "--json"], "");
        let got: Value = serde_json::from_slice(&got.stdout).unwrap();
        got["revision"].as_str().unwrap().to_owned()
    };
    let put = s.artidir(
        &["put", "main:apps/w/data/board.json", "--base", &base],
        "{ \"n\": 1 }\n",
    );
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    let cases: [(&[&str], &str); 3] = [
        (&["put", "main:apps/w/app.html", "--create"], "x"),
        (
            &["put", "main:apps/w/data/board.json", "--create"],
            "{ \"n\": 2 }\n",
        ),
        (
            &["put", "main:apps/w/data/board.json", "--base", &base],
            "{ \"n\": 2 }\n",
        ),
    ];
    for (args, input) in cases {
        let said = s.artidir(args, input);
        assert_eq!(said.status.code(), Some(1), "{args:?}");
        let json = s.artidir(&[args, &["--json"]].concat(), input);
        let json: Value = serde_json::from_slice(&json.stdout).unwrap();
        let hint = json["error"]["hint"].as_str().expect("a hint");
        let lines: Vec<String> = text(&said.stderr).lines().map(str::to_owned).collect();
        assert_eq!(lines.len(), 2, "{args:?}: {lines:?}");
        assert!(lines[0].starts_with("artidir put: "), "{lines:?}");
        assert_eq!(lines[1], format!("hint: {hint}"), "{args:?}");
    }
    let missing = s.artidir(&["get", "main:apps/w/data/none.json"], "");
    assert_eq!(missing.status.code(), Some(1));
    assert_eq!(
        text(&missing.stderr),
        "artidir get: not_found (ref=\"main:apps/w/data/none.json\")\n",
        "no next step, so the reason's line alone"
    );
}

#[test]
fn get_and_put_work_like_a_guest_save_by_ref_or_by_path() {
    let s = Scratch::workspace();
    let got = s.artidir(&["get", "main:apps/w/data/board.json", "--json"], "");
    assert_eq!(got.status.code(), Some(0), "{}", text(&got.stderr));
    let got: Value = serde_json::from_slice(&got.stdout).unwrap();
    assert_eq!(got["content"], "{ \"n\": 0 }\n");
    let base = got["revision"].as_str().unwrap().to_owned();
    let by_path = s.artidir(&["get", "apps/w/data/board.json"], "");
    assert_eq!(text(&by_path.stdout), "{ \"n\": 0 }\n");
    let put = s.artidir(
        &["put", "apps/w/data/board.json", "--base", &base],
        "{ \"n\": 1 }\n",
    );
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    assert!(text(&put.stdout).starts_with("sha256:"));
    let stale = s.artidir(
        &[
            "put",
            "main:apps/w/data/board.json",
            "--base",
            &base,
            "--json",
        ],
        "{ \"n\": 2 }\n",
    );
    assert_eq!(stale.status.code(), Some(1));
    let stale: Value = serde_json::from_slice(&stale.stdout).unwrap();
    assert_eq!(stale["error"]["reason"], "conflict");
    assert!(
        stale["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("current.revision"),
        "a conflict names the next step"
    );
    assert_eq!(
        stale["error"]["current"]["content"], "{ \"n\": 1 }\n",
        "put sends text, so the current content comes back as text"
    );
    let bad = s.artidir(
        &["put", "main:apps/w/data/board.json", "--base", &base],
        "{ \"x\": 1 }",
    );
    assert_eq!(bad.status.code(), Some(1));
    assert!(
        text(&bad.stderr).contains("schema_violation"),
        "{}",
        text(&bad.stderr)
    );
    let created = s.artidir(
        &["put", "main:apps/w/data/2026/09/today.md", "--create"],
        "# Today\n",
    );
    assert_eq!(created.status.code(), Some(0), "{}", text(&created.stderr));
    assert_eq!(
        std::fs::read_to_string(s.0.join("ws/apps/w/data/2026/09/today.md")).unwrap(),
        "# Today\n"
    );
    let again = s.artidir(
        &["put", "main:apps/w/data/2026/09/today.md", "--create"],
        "x",
    );
    assert!(text(&again.stderr).contains("exists"));
    let outside = s.artidir(&["put", "notes.md", "--base", &base], "x");
    assert_eq!(outside.status.code(), Some(1));
    assert!(
        text(&outside.stderr).contains("forbidden"),
        "{}",
        text(&outside.stderr)
    );
    let code = s.artidir(&["put", "main:apps/w/app.html", "--create"], "x");
    assert!(
        text(&code.stderr).contains("forbidden"),
        "{}",
        text(&code.stderr)
    );
    // A refusal says why, and what to do next (spec/cli.md §2.2).
    let code = s.artidir(&["put", "main:apps/w/app.html", "--create", "--json"], "x");
    let code: Value = serde_json::from_slice(&code.stdout).unwrap();
    assert_eq!(code["error"]["detail"], "not_granted");
    assert!(
        code["error"]["hint"].as_str().unwrap().contains("data/"),
        "{code}"
    );
    s.file("ws/apps/broken/app.html", "<p>");
    s.file("ws/apps/broken/arti.json", "{ oops");
    let broken = s.artidir(
        &["put", "main:apps/broken/data/x.json", "--create", "--json"],
        "{}",
    );
    let broken: Value = serde_json::from_slice(&broken.stdout).unwrap();
    assert_eq!(broken["error"]["detail"], "read_only");
    assert!(
        broken["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("artidir check"),
        "{broken}"
    );
    let nowhere = s.artidir(&["get", "/"], "");
    assert_eq!(nowhere.status.code(), Some(1));
    assert!(text(&nowhere.stderr).contains("outside every known source"));
    // A path is inside a source before its folders are made, as a Ref is:
    // `put --create` makes them.
    let answer = s.0.join("ws/apps/w/data/answers/2026/q1.md");
    let answer = answer.to_str().unwrap();
    let missing = s.artidir(&["get", answer], "");
    assert_eq!(missing.status.code(), Some(1));
    assert!(
        text(&missing.stderr).contains("not_found"),
        "{}",
        text(&missing.stderr)
    );
    let made = s.artidir(&["put", answer, "--create"], "# Q1\n");
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    assert_eq!(std::fs::read_to_string(answer).unwrap(), "# Q1\n");
    // Neither a folder that is in no source, nor one that climbs out of
    // folders that are not there, nor one a link takes out of the source.
    std::fs::create_dir_all(s.0.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(s.0.join("elsewhere"), s.0.join("ws/apps/w/data/out")).unwrap();
    for outside in [
        "elsewhere/none/x.md",
        "ws/apps/w/data/none/../x.md",
        "ws/apps/w/data/out/none/x.md",
    ] {
        let path = s.0.join(outside);
        let refused = s.artidir(&["put", path.to_str().unwrap(), "--create"], "x");
        assert_eq!(refused.status.code(), Some(1), "{outside}");
        assert!(
            text(&refused.stderr).contains("outside every known source"),
            "{outside}: {}",
            text(&refused.stderr)
        );
    }
    assert!(!s.0.join("elsewhere/none").exists());
    // A link to a folder that is not there is refused as its Ref is, and
    // nothing is made where it points.
    std::os::unix::fs::symlink(s.0.join("gone"), s.0.join("ws/apps/w/data/lost")).unwrap();
    let lost = s.0.join("ws/apps/w/data/lost/x.md");
    let lost = s.artidir(&["put", lost.to_str().unwrap(), "--create"], "x");
    let named = s.artidir(&["put", "main:apps/w/data/lost/x.md", "--create"], "x");
    assert_eq!(lost.status.code(), Some(1));
    assert_eq!(text(&lost.stderr), text(&named.stderr));
    assert!(!s.0.join("gone").exists());
    let flags = s.artidir(
        &[
            "get",
            "main:notes.md",
            "--source",
            &format!("main={}", s.0.join("ws").display()),
        ],
        "",
    );
    assert_eq!(text(&flags.stdout), "a note\n");
    let history = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .count();
    assert!(
        history >= 2,
        "writes are recorded in machine state's history"
    );
}

/// A put refused for want of room — the app's `data/` at `DataMaxFiles` —
/// or of access — a folder the system will not let it write — says so and
/// names the next step (`spec/cli.md` §2.2).
#[test]
fn a_put_without_room_or_access_names_the_next_step() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::workspace();
    let runs = s.0.join("ws/apps/w/data/runs");
    std::fs::create_dir_all(&runs).unwrap();
    // With data/board.json, the app's data holds DataMaxFiles files.
    for i in 1..artidir_core::limits::DATA_MAX_FILES {
        std::fs::File::create(runs.join(format!("{i}.txt"))).unwrap();
    }
    let full = s.artidir(
        &[
            "put",
            "main:apps/w/data/runs/next.txt",
            "--create",
            "--json",
        ],
        "x",
    );
    assert_eq!(full.status.code(), Some(1));
    let full: Value = serde_json::from_slice(&full.stdout).unwrap();
    assert_eq!(
        (&full["error"]["reason"], &full["error"]["cap"]),
        (&json!("too_large"), &json!("DataMaxFiles"))
    );
    assert!(
        full["error"]["hint"].as_str().unwrap().contains("data/"),
        "{full}"
    );
    std::fs::remove_dir_all(&runs).unwrap();
    s.file("ws/apps/w/data/shut/kept.md", "x");
    let shut = s.0.join("ws/apps/w/data/shut");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
    let denied = s.artidir(
        &["put", "main:apps/w/data/shut/new.md", "--create", "--json"],
        "x",
    );
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(denied.status.code(), Some(1));
    let denied: Value = serde_json::from_slice(&denied.stdout).unwrap();
    assert_eq!(
        (&denied["error"]["reason"], &denied["error"]["detail"]),
        (&json!("unavailable"), &json!("denied"))
    );
    assert!(
        denied["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("read-only"),
        "{denied}"
    );
}

#[test]
fn put_keeps_the_name_its_caller_declares_in_history() {
    let s = Scratch::workspace();
    let got = s.artidir(&["get", "main:apps/w/data/board.json", "--json"], "");
    let got: Value = serde_json::from_slice(&got.stdout).unwrap();
    let base = got["revision"].as_str().unwrap().to_owned();
    let put = s.artidir(
        &[
            "put",
            "main:apps/w/data/board.json",
            "--base",
            &base,
            "--by",
            "notes-agent",
        ],
        "{ \"n\": 1 }\n",
    );
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    let records: Vec<String> = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(
        records
            .iter()
            .any(|r| r.contains(r#""principal":"cli""#) && r.contains(r#""by":"notes-agent""#)),
        "{records:?}"
    );
}

/// `spec/cli.md` §1: without `--by`, `ARTIDIR_BY` names the writer, so an
/// agent that a runner starts with it set names itself without the flag;
/// `--by` wins over it.
#[test]
fn put_takes_its_writer_from_artidir_by_when_by_is_absent() {
    let s = Scratch::workspace();
    let got = s.artidir(&["get", "main:apps/w/data/board.json", "--json"], "");
    let got: Value = serde_json::from_slice(&got.stdout).unwrap();
    let base = got["revision"].as_str().unwrap().to_owned();
    let vars = [("ARTIDIR_BY", "desk-agent")];
    let put = s.artidir_with(
        &["put", "main:apps/w/data/board.json", "--base", &base],
        "{ \"n\": 1 }\n",
        &vars,
    );
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    let base = text(&put.stdout).trim().to_owned();
    let put = s.artidir_with(
        &[
            "put",
            "main:apps/w/data/board.json",
            "--base",
            &base,
            "--by",
            "notes-agent",
        ],
        "{ \"n\": 2 }\n",
        &vars,
    );
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    let records: Vec<String> = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    let by = |name: &str| {
        records
            .iter()
            .filter(|r| r.contains(&format!(r#""by":"{name}""#)))
            .count()
    };
    assert_eq!((by("desk-agent"), by("notes-agent")), (1, 1), "{records:?}");
}

/// `spec/cli.md` §1, §4: `put --run` names the run of its write, and
/// without it `ARTIDIR_RUN` does; an id out of the grammar is dropped, and
/// the write goes on.
#[test]
fn put_names_its_run_from_run_or_artidir_run() {
    let s = Scratch::workspace();
    let board = "main:apps/w/data/board.json";
    let got = s.artidir(&["get", board, "--json"], "");
    let got: Value = serde_json::from_slice(&got.stdout).unwrap();
    let mut base = got["revision"].as_str().unwrap().to_owned();
    let mut put = |extra: &[&str], vars: &[(&str, &str)], n: u32| {
        let mut args = vec!["put", board, "--base", base.as_str()];
        args.extend_from_slice(extra);
        let put = s.artidir_with(&args, &format!("{{ \"n\": {n} }}\n"), vars);
        assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
        base = text(&put.stdout).trim().to_owned();
    };
    put(&["--run", "nightly-1"], &[], 1);
    put(&[], &[("ARTIDIR_RUN", "nightly-2")], 2);
    put(&["--run", "nightly-3"], &[("ARTIDIR_RUN", "nightly-2")], 3);
    put(&["--run", "Nightly 4"], &[], 4);
    put(&[], &[], 5);
    let written = std::fs::read_to_string(s.0.join("ws/apps/w/data/board.json")).unwrap();
    assert_eq!(written, "{ \"n\": 5 }\n", "every write went on");
    let records: Vec<String> = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    let run = |id: &str| {
        records
            .iter()
            .filter(|r| r.contains(&format!(r#""run":"{id}""#)))
            .count()
    };
    assert_eq!(
        (run("nightly-1"), run("nightly-2"), run("nightly-3")),
        (1, 1, 1),
        "{records:?}"
    );
    let unnamed = records.iter().filter(|r| !r.contains(r#""run""#)).count();
    assert_eq!(unnamed, 2, "the id out of grammar, and none: {records:?}");
}

/// `spec/cli.md` §1: `put --propose --as <name>` keeps the content as the
/// named agent's proposal and changes no file. It reads the disk with
/// `get`, so its next proposal is guarded by the disk; it meets every
/// refusal `put` meets; and a name the Agents settings hold no set for is
/// refused, one out of the grammar a usage error.
#[test]
fn put_propose_keeps_the_named_agents_proposal_and_changes_no_file() {
    let s = Scratch::workspace();
    let board = "main:apps/w/data/board.json";
    let revision = |s: &Scratch| {
        let got = s.artidir(&["get", board, "--json"], "");
        let got: Value = serde_json::from_slice(&got.stdout).unwrap();
        got["revision"].as_str().unwrap().to_owned()
    };
    let proposals = |s: &Scratch| -> Vec<Value> {
        let Ok(entries) = std::fs::read_dir(s.0.join("state/proposals/scout")) else {
            return Vec::new();
        };
        let mut records: Vec<Value> = entries
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .map(|p| serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap())
            .collect();
        records.sort_by_key(|r| r["id"].as_str().unwrap_or_default().to_owned());
        records
    };
    let base = revision(&s);
    let propose = |s: &Scratch, extra: &[&str], content: &str| {
        let mut args = vec!["put", board, "--propose", "--as"];
        args.extend_from_slice(extra);
        s.artidir_with(&args, content, &[("ARTIDIR_BY", "someone-else")])
    };

    let unknown = propose(&s, &["scout", "--base", &base, "--json"], "{ \"n\": 1 }\n");
    assert_eq!(unknown.status.code(), Some(1), "{}", text(&unknown.stderr));
    let error: Value = serde_json::from_slice(&unknown.stdout).unwrap();
    assert_eq!(
        (&error["error"]["reason"], &error["error"]["detail"]),
        (&json!("forbidden"), &json!("not_granted")),
        "{error}"
    );
    assert!(error["error"]["hint"].as_str().unwrap().contains("Agents"));
    let bad = propose(&s, &["Scout", "--base", &base], "{ \"n\": 1 }\n");
    assert_eq!(bad.status.code(), Some(2), "{}", text(&bad.stderr));
    for args in [
        vec!["put", board, "--propose", "--base", &base],
        vec!["put", board, "--as", "scout", "--base", &base],
    ] {
        let half = s.artidir(&args, "{ \"n\": 1 }\n");
        assert_eq!(half.status.code(), Some(2), "{args:?}");
    }
    assert!(proposals(&s).is_empty());

    s.file(
        "state/agents.json",
        r#"{ "version": 1, "named": { "scout": {} } }"#,
    );
    let before = s.tree();
    let kept = propose(
        &s,
        &["scout", "--base", &base, "--run", "nightly-1"],
        "{ \"n\": 1 }\n",
    );
    assert_eq!(kept.status.code(), Some(0), "{}", text(&kept.stderr));
    let first = text(&kept.stdout).trim().to_owned();
    assert!(first.starts_with("p-"), "{first}");
    let records = proposals(&s);
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(
        (&records[0]["id"], &records[0]["agent"], &records[0]["run"]),
        (&json!(first), &json!("scout"), &json!("nightly-1")),
        "{records:?}"
    );
    let ws = |tree: &std::collections::BTreeMap<String, _>| -> Vec<String> {
        tree.keys()
            .filter(|k| k.starts_with("ws"))
            .cloned()
            .collect()
    };
    assert_eq!(
        ws(&s.tree()),
        ws(&before),
        "no file in the workspace changed"
    );
    assert_eq!(
        std::fs::read_to_string(s.0.join("ws/apps/w/data/board.json")).unwrap(),
        "{ \"n\": 0 }\n"
    );
    assert!(
        !s.0.join("state/history/activity").exists()
            || std::fs::read_dir(s.0.join("state/history/activity"))
                .unwrap()
                .next()
                .is_none(),
        "a proposal is no write in history"
    );

    // The disk moves on: the old base is a conflict, the one get reads is
    // the proposal's base, under the same agent's one proposal for the file.
    s.file("ws/apps/w/data/board.json", "{ \"n\": 5 }\n");
    let stale = propose(&s, &["scout", "--base", &base], "{ \"n\": 2 }\n");
    assert_eq!(stale.status.code(), Some(1), "{}", text(&stale.stderr));
    assert!(
        text(&stale.stderr).contains("conflict"),
        "{}",
        text(&stale.stderr)
    );
    let now = revision(&s);
    let again = propose(&s, &["scout", "--base", &now, "--json"], "{ \"n\": 6 }\n");
    assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
    let report: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(report["ref"], board, "{report}");
    assert_eq!(report.get("revision"), None, "{report}");
    let records = proposals(&s);
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["id"], report["proposal"], "{records:?}");
    assert_eq!(records[0]["base"], json!(now), "{records:?}");

    // Every refusal of put: a create over a file, outside data/, bytes
    // that are not JSON, and bytes the schema refuses.
    for (args, content, reason) in [
        (vec![board, "--create"], "{ \"n\": 1 }\n", "exists"),
        (
            vec!["main:apps/w/app.html", "--base", now.as_str()],
            "<p>x</p>",
            "forbidden",
        ),
        (
            vec![board, "--base", now.as_str()],
            "{ oops",
            "invalid_json",
        ),
        (
            vec![board, "--base", now.as_str()],
            "{ \"m\": 1 }",
            "schema_violation",
        ),
    ] {
        let mut all = vec!["put"];
        all.extend_from_slice(&args);
        all.extend_from_slice(&["--propose", "--as", "scout", "--json"]);
        let refused = s.artidir(&all, content);
        assert_eq!(refused.status.code(), Some(1), "{all:?}");
        let error: Value = serde_json::from_slice(&refused.stdout).unwrap();
        assert_eq!(error["error"]["reason"], reason, "{all:?}: {error}");
    }
    assert_eq!(proposals(&s).len(), 1, "nothing more was kept");
}

/// `spec/cli.md` §2.2: a refusal's line on standard error shows the
/// argument and the Refs it names as text output shows a name, so what
/// moves or hides text is written as an escape, a usage error's line too.
#[test]
fn a_refusal_line_writes_what_moves_or_hides_text_as_escapes() {
    let s = Scratch::workspace();
    let elsewhere = s.0.join("else\u{202e}where\u{1b}[2J.json");
    let bad_source = format!("b\u{202e}x\u{1b}[2J={}", s.0.join("ws").display());
    std::fs::create_dir_all(s.0.join("ws/apps/there\u{202e}x\u{9b}31m")).unwrap();
    for (args, code) in [
        (vec!["get", elsewhere.to_str().unwrap()], 1),
        (vec!["scaffold", "list", "apps/there\u{202e}x\u{9b}31m"], 1),
        (vec!["scaffold", "nothing", "apps/new\u{202e}x\u{1b}[2J"], 2),
        (vec!["get", "nowhere:\u{202e}x\u{1b}[2J"], 1),
        (vec!["get", "main:apps/w/data/\u{202e}none.json"], 1),
        (vec!["device", "renew", "Kitchen\u{202e}\u{1b}[2J"], 1),
        (vec!["get", "main:notes.md", "--source", &bad_source], 2),
    ] {
        let said = s.artidir(&args, "");
        assert_eq!(said.status.code(), Some(code), "{args:?}");
        let line = text(&said.stderr);
        assert!(
            !line.contains('\u{202e}') && !line.contains('\u{1b}'),
            "{args:?}: {line:?}"
        );
        assert!(line.contains("\\u{202e}"), "{args:?}: {line:?}");
    }
    // What a verb that made something prints of the name, on standard
    // output, too.
    let made = s.artidir(&["scaffold", "list", "apps/made\u{202e}x\u{9b}31m"], "");
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    assert!(
        text(&made.stdout).starts_with("created apps/made\\u{202e}x\\u{9b}31m/ from list:\n"),
        "{}",
        text(&made.stdout)
    );
}

/// `spec/cli.md` §2.2: with `--json`, a verb that refuses or fails writes
/// one path-free JSON object on standard output and nothing on standard
/// error; a usage error stays text.
#[test]
fn a_refusal_under_json_is_one_json_object_on_standard_output() {
    let s = Scratch::workspace();
    let refused = |output: &Output, code: i32| -> Value {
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
    };

    let missing = s.artidir(&["get", "main:apps/w/data/none.json", "--json"], "");
    let missing = refused(&missing, 1);
    assert_eq!(missing["error"]["reason"], "not_found");
    golden(
        "get-refused.json",
        &serde_json::to_string_pretty(&missing).unwrap(),
    );

    let elsewhere = s.0.join("elsewhere/board.json");
    let elsewhere = elsewhere.to_str().unwrap();
    for args in [
        vec!["get", elsewhere, "--json"],
        vec!["put", elsewhere, "--create", "--json"],
        vec!["logs", elsewhere, "--json"],
    ] {
        let outside = refused(&s.artidir(&args, "x"), 1);
        assert_eq!(outside["error"]["reason"], "unavailable", "{args:?}");
        assert!(outside["error"]["hint"].is_string(), "{args:?}");
        assert!(outside["error"].get("detail").is_none(), "{args:?}");
    }

    let exists = s.artidir(
        &["put", "main:apps/w/data/board.json", "--create", "--json"],
        "{ \"n\": 5 }\n",
    );
    let exists = refused(&exists, 1);
    assert_eq!(exists["error"]["reason"], "exists");
    golden(
        "put-refused.json",
        &serde_json::to_string_pretty(&exists).unwrap(),
    );

    let unknown = s.artidir(&["get", "nowhere:notes.md", "--json"], "");
    let unknown = refused(&unknown, 1);
    assert_eq!(unknown["error"]["reason"], "invalid_ref");

    // Without a home folder or ARTIDIR_STATE_DIR there is no machine state.
    for args in [["doctor", "--json"], ["contract", "--json"]] {
        let homeless = Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(args)
            .env_remove("HOME")
            .env_remove("ARTIDIR_STATE_DIR")
            .env_remove("ARTIDIR_WORKSPACE")
            .output()
            .unwrap();
        if args[0] == "contract" {
            assert_eq!(homeless.status.code(), Some(0), "contract needs no state");
            continue;
        }
        let homeless = refused(&homeless, 3);
        assert_eq!(homeless["error"]["reason"], "internal");
        assert!(homeless["error"]["hint"].is_string());
    }

    // Machine state inside the default workspace is a usage error too.
    std::fs::create_dir_all(s.0.join("ws/.state")).unwrap();
    let nested = s.0.join("ws/.state");
    let nested = s.artidir_with(
        &["get", "main:notes.md", "--json"],
        "",
        &[("ARTIDIR_STATE_DIR", nested.to_str().unwrap())],
    );
    assert_eq!(nested.status.code(), Some(2), "{}", text(&nested.stderr));
    assert_eq!(text(&nested.stdout), "");
    assert!(
        text(&nested.stderr).contains("artidir's machine state")
            && text(&nested.stderr).contains("ARTIDIR_WORKSPACE"),
        "{}",
        text(&nested.stderr)
    );

    // An argument the command cannot use is a usage error, in text.
    for (args, says) in [
        (
            vec![
                "get",
                "main:notes.md",
                "--json",
                "--source",
                "no-equals-sign",
            ],
            "id=path",
        ),
        (
            vec!["get", "main:notes.md", "--json", "--source", "Main=."],
            "not a source id",
        ),
        (
            vec![
                "get",
                "main:notes.md",
                "--json",
                "--source",
                "main=.",
                "--source",
                "apps=apps",
            ],
            "whose folders do not overlap",
        ),
        (
            vec![
                "get",
                "main:notes.md",
                "--json",
                "--source",
                "main=.",
                "--source",
                "up=..",
            ],
            "artidir's machine state",
        ),
        (
            vec![
                "put",
                "main:apps/w/data/n.json",
                "--create",
                "--json",
                "--from",
                "absent.json",
            ],
            "--from",
        ),
    ] {
        let usage = s.artidir(&args, "");
        assert_eq!(usage.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&usage.stdout), "", "{args:?}");
        assert!(
            text(&usage.stderr).contains(says),
            "{args:?}: {}",
            text(&usage.stderr)
        );
    }
}

/// `spec/cli.md` §4: an `ARTIDIR_STATE_DIR`, `ARTIDIR_WORKSPACE`, or
/// `HOME` set and empty, or only spaces, names no folder, where read as a
/// path it would name the folder the command runs in. Each command that
/// builds a path from it refuses it in words, exit 3, before it makes
/// anything there.
#[test]
fn a_blank_folder_variable_is_refused_before_anything_is_made() {
    let s = Scratch::empty("empty-var");
    for folder in ["here", "home"] {
        std::fs::create_dir_all(s.0.join(folder)).unwrap();
    }
    let verbs = [
        &["doctor"][..],
        &["usage"],
        &["get", "main:notes.md"],
        &["device", "list"],
        &["core", "--stdio"],
        &["serve"],
    ];
    let home = s.0.join("home");
    let (state, ws) = (s.0.join("state"), s.0.join("ws"));
    // Each variable blank, and the others as a command needs them: HOME
    // where machine state, the workspace, or both are built from it.
    let cases: [(&str, &[(&str, &std::path::Path)]); 4] = [
        (
            "ARTIDIR_STATE_DIR",
            &[("HOME", &home), ("ARTIDIR_WORKSPACE", &ws)],
        ),
        (
            "ARTIDIR_WORKSPACE",
            &[("HOME", &home), ("ARTIDIR_STATE_DIR", &state)],
        ),
        ("HOME", &[]),
        ("HOME", &[("ARTIDIR_STATE_DIR", &state)]),
    ];
    for (var, others) in cases {
        for value in ["", "  "] {
            for args in verbs {
                let mut command = Command::new(env!("CARGO_BIN_EXE_artidir"));
                command
                    .args(args)
                    .current_dir(s.0.join("here"))
                    .env_remove("ARTIDIR_STATE_DIR")
                    .env_remove("ARTIDIR_WORKSPACE")
                    .env_remove("XDG_CONFIG_HOME")
                    .env(var, value);
                for (other, path) in others {
                    command.env(other, path);
                }
                let out = finished(&mut command);
                let said = text(&out.stderr);
                assert_eq!(
                    out.status.code(),
                    Some(3),
                    "{var}={value:?} {args:?}: {said}"
                );
                assert!(
                    said.contains(&format!("{var} is empty")),
                    "{var}={value:?} {args:?}: {said}"
                );
                let made: Vec<_> = std::fs::read_dir(s.0.join("here")).unwrap().collect();
                assert!(made.is_empty(), "{var}={value:?} {args:?} made {made:?}");
            }
        }
    }
    // HOME blank where nothing is built from it: only doctor, which reads
    // the places agents read skills from below it, refuses it.
    for (args, refused) in [(&["doctor"][..], true), (&["device", "list"], false)] {
        let out = finished(
            Command::new(env!("CARGO_BIN_EXE_artidir"))
                .args(args)
                .current_dir(s.0.join("here"))
                .env_remove("XDG_CONFIG_HOME")
                .env("HOME", "")
                .env("ARTIDIR_STATE_DIR", &state)
                .env("ARTIDIR_WORKSPACE", &ws),
        );
        let said = text(&out.stderr);
        assert_eq!(said.contains("HOME is empty"), refused, "{args:?}: {said}");
        let made: Vec<_> = std::fs::read_dir(s.0.join("here")).unwrap().collect();
        assert!(made.is_empty(), "{args:?} made {made:?}");
    }
    // XDG_CONFIG_HOME empty or relative is ignored, as the XDG Base
    // Directory specification says: machine state is made in ~/.config.
    // macOS builds machine state from HOME alone.
    if !cfg!(target_os = "macos") {
        for value in ["", "  ", "relative"] {
            let out = finished(
                Command::new(env!("CARGO_BIN_EXE_artidir"))
                    .args(["device", "list"])
                    .current_dir(s.0.join("here"))
                    .env_remove("ARTIDIR_STATE_DIR")
                    .env("ARTIDIR_WORKSPACE", &ws)
                    .env("HOME", &home)
                    .env("XDG_CONFIG_HOME", value),
            );
            assert_eq!(
                out.status.code(),
                Some(0),
                "{value:?}: {}",
                text(&out.stderr)
            );
            let made: Vec<_> = std::fs::read_dir(s.0.join("here")).unwrap().collect();
            assert!(made.is_empty(), "XDG_CONFIG_HOME={value:?} made {made:?}");
        }
    }
    // The helper's own flags for tests: an empty value is a usage error.
    for flag in ["--state", "--workspace"] {
        let out = finished(
            Command::new(env!("CARGO_BIN_EXE_artidir"))
                .args(["core", "--stdio", flag, ""])
                .current_dir(s.0.join("here"))
                .env("HOME", s.0.join("home"))
                .env("ARTIDIR_STATE_DIR", s.0.join("state"))
                .env("ARTIDIR_WORKSPACE", s.0.join("ws")),
        );
        let said = text(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{flag}: {said}");
        assert!(said.contains(flag), "{flag}: {said}");
        let made: Vec<_> = std::fs::read_dir(s.0.join("here")).unwrap().collect();
        assert!(made.is_empty(), "{flag} made {made:?}");
    }
}

/// `spec/cli.md` §1: by itself the contract prints what every app needs and
/// names every other section, and each prints by that name. An agent's tools
/// show it only so much of what one command prints (Claude Code, 30,000
/// characters by default), so what an agent runs stays well under it.
#[test]
fn the_contract_prints_what_every_app_needs_and_each_section_by_its_name() {
    const MOST: usize = 10 * 1024;
    let print = |args: &[&str]| {
        let out = artidir_in_repo(&[&["contract"], args].concat());
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&out.stderr)
        );
        text(&out.stdout)
    };
    let whole = print(&["--all"]);
    let (needed, rest) = whole.split_at(whole.find("## Folders\n").unwrap());
    let first = print(&[]);
    assert!(first.starts_with(needed), "{first}");
    assert!(first.contains("\n## Templates\n\n`blank`, "), "{first}");
    assert!(first.len() <= MOST, "{} bytes", first.len());

    let names: Vec<&str> = first[first.find("## More sections\n").unwrap()..]
        .lines()
        .filter_map(|line| line.strip_prefix("- `")?.strip_suffix('`'))
        .collect();
    assert!(names.contains(&"an-agent-that-fills-an-app"), "{names:?}");
    // Each by its name, in the contract's order, is all the rest of it.
    let mut sections = Vec::new();
    for name in &names {
        let section = print(&[name]);
        assert!(section.starts_with("## "), "{name}: {section}");
        assert!(section.len() <= MOST, "{name}: {} bytes", section.len());
        sections.push(section);
    }
    let templates = print(&["templates"]);
    let all_but_templates = rest.replace(&format!("{templates}\n"), "");
    assert_eq!(sections.join("\n"), all_but_templates);
    // Several at once, one of them by its title.
    assert_eq!(
        print(&["The app's icon", "icons"]),
        [print(&["the-apps-icon"]), print(&["icons"])].join("\n")
    );

    // A name it does not have is a usage error that says which it has, and
    // prints none of the others asked for.
    let unknown = artidir_in_repo(&["contract", "folders", "colors"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(text(&unknown.stdout), "");
    let said = text(&unknown.stderr);
    assert!(
        said.contains("`colors`") && said.contains("limits"),
        "{said}"
    );
}

/// `spec/cli.md` §3: an output closed before what `get`, `put`, or
/// `contract` prints is exit 3, never a panic, and what `put` wrote stays
/// written.
#[test]
fn get_put_and_contract_end_with_exit_3_on_a_closed_output() {
    let s = Scratch::workspace();
    s.file("content.json", "{ \"n\": 1 }\n");
    let from = s.0.join("content.json").display().to_string();
    let closed = |args: &[&str]| {
        let (reader, mut writer) = std::io::pipe().unwrap();
        drop(reader);
        // A child another test starts in the moment the pipe is made can
        // be handed its reading end, and holds it until its exec, or until
        // it ends where the end was not yet marked to close there; a verb
        // that writes meanwhile writes into an open pipe and ends 0. A
        // write that fails here says the output is closed for every
        // process, before the verb starts.
        let begun = std::time::Instant::now();
        while writer.write(b"\n").is_ok() {
            assert!(begun.elapsed().as_secs() < 30, "the output stays open");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let out = Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(args)
            .current_dir(s.0.join("ws"))
            .env("ARTIDIR_STATE_DIR", s.0.join("state"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
            .env_remove("ARTIDIR_BY")
            .env_remove("ARTIDIR_RUN")
            .stdin(Stdio::null())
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
    closed(&["contract"]);
    closed(&["contract", "--json"]);
    closed(&["get", "notes.md"]);
    closed(&["get", "notes.md", "--json"]);
    let board = "main:apps/w/data/board.json";
    let read = s.artidir(&["get", board, "--json"], "");
    let base: Value = serde_json::from_slice(&read.stdout).unwrap();
    let base = base["revision"].as_str().unwrap().to_owned();
    closed(&["put", board, "--base", &base, "--from", &from]);
    let written = std::fs::read_to_string(s.0.join("ws/apps/w/data/board.json")).unwrap();
    assert_eq!(written, "{ \"n\": 1 }\n", "what it wrote stays written");
    closed(&[
        "put",
        "main:apps/w/data/new.json",
        "--create",
        "--from",
        &from,
        "--json",
    ]);
    assert!(s.0.join("ws/apps/w/data/new.json").exists());
}

#[test]
fn logs_print_what_the_app_reported_and_open_names_its_url() {
    let s = Scratch::workspace();
    // A guest reports through the helper, as the desktop host forwards it.
    let mut helper = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio"])
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = helper.stdin.take().unwrap();
    let mut output = BufReader::new(helper.stdout.take().unwrap()).lines();
    let mut ask = |line: Value| -> Value {
        writeln!(input, "{line}").unwrap();
        serde_json::from_str(&output.next().unwrap().unwrap()).unwrap()
    };
    let opened = ask(
        json!({"as": "shell", "msg": {"jsonrpc": "2.0", "id": 1, "method": "guest.open", "params": {"ref": "main:apps/w"}}}),
    );
    let instance = opened["msg"]["result"]["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let reported = ask(
        json!({"as": instance, "msg": {"jsonrpc": "2.0", "id": 2, "method": "diagnostics.report", "params": {"level": "error", "message": "boom", "source": "app.html", "line": 4}}}),
    );
    assert_eq!(reported["msg"]["result"], json!({}));
    drop(input);
    assert!(helper.wait().unwrap().success());
    let logs = s.artidir(&["logs", "apps/w", "--since", "PT1H"], "");
    assert_eq!(logs.status.code(), Some(0), "{}", text(&logs.stderr));
    let line = text(&logs.stdout);
    assert!(line.ends_with(" error app.html:4 boom\n"), "{line}");
    let json = s.artidir(&["logs", "main:apps/w", "--json"], "");
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(json["entries"][0]["message"], "boom");
    let future = s.artidir(
        &["logs", "main:apps/w", "--since", "2999-01-01T00:00:00Z"],
        "",
    );
    assert_eq!(text(&future.stdout), "");
    let bad = s.artidir(&["logs", "main:apps/w", "--since", "soon"], "");
    assert_eq!(bad.status.code(), Some(2));
    // One duration form, a card's `expect`'s (spec/format.md §3.1).
    let short = s.artidir(&["logs", "main:apps/w", "--since", "2m"], "");
    assert_eq!(short.status.code(), Some(2));
    assert!(
        text(&short.stderr).contains("PT2M"),
        "{}",
        text(&short.stderr)
    );
    let url = s.artidir(&["open", "apps/w", "--print"], "");
    assert_eq!(text(&url.stdout), "artidir://open/main:apps/w\n");
}

#[test]
fn logs_show_what_a_guest_wrote_on_one_line_with_nothing_a_terminal_acts_on() {
    // A guest writes its reports: here one that would set the terminal's
    // title and forge an entry of its own, from a source that colors
    // everything after it.
    let s = Scratch::workspace();
    let message = "boom\u{1b}]0;pwned\u{7}\n2026-01-01T00:00:00Z info all is well\u{2028}\u{202e}";
    let source = "app.html\u{1b}[31m";
    let mut helper = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio"])
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = helper.stdin.take().unwrap();
    let mut output = BufReader::new(helper.stdout.take().unwrap()).lines();
    let mut ask = |line: Value| -> Value {
        writeln!(input, "{line}").unwrap();
        serde_json::from_str(&output.next().unwrap().unwrap()).unwrap()
    };
    let opened = ask(
        json!({"as": "shell", "msg": {"jsonrpc": "2.0", "id": 1, "method": "guest.open", "params": {"ref": "main:apps/w"}}}),
    );
    let instance = opened["msg"]["result"]["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let reported = ask(
        json!({"as": instance, "msg": {"jsonrpc": "2.0", "id": 2, "method": "diagnostics.report", "params": {"level": "error", "message": message, "source": source, "line": 4}}}),
    );
    assert_eq!(reported["msg"]["result"], json!({}));
    drop(input);
    assert!(helper.wait().unwrap().success());

    let logs = s.artidir(&["logs", "apps/w"], "");
    assert_eq!(logs.status.code(), Some(0), "{}", text(&logs.stderr));
    let out = text(&logs.stdout);
    assert_eq!(out.lines().count(), 1, "one entry, one line: {out:?}");
    assert!(
        !out.chars()
            .any(|c| (c.is_control() && c != '\n') || matches!(c, '\u{2028}' | '\u{202e}')),
        "{out:?}"
    );
    assert!(
        out.ends_with(
            " error app.html\\u{1b}[31m:4 boom\\u{1b}]0;pwned\\u{7}\\n2026-01-01T00:00:00Z info all is well\\u{2028}\\u{202e}\n"
        ),
        "{out}"
    );
    let json = s.artidir(&["logs", "apps/w", "--json"], "");
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(json["entries"][0]["message"], message, "JSON is exact");
    assert_eq!(json["entries"][0]["source"], source);
}

#[test]
fn scaffold_makes_an_app_where_nothing_is_and_never_writes_over_anything() {
    let s = Scratch::workspace();
    let made = s.artidir(&["scaffold", "list", "apps/groceries"], "");
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    let out = text(&made.stdout);
    assert!(
        out.starts_with("created apps/groceries/ from list"),
        "{out}"
    );
    assert!(
        !out.contains(&s.0.display().to_string()),
        "no native path: {out}"
    );
    let app = s.0.join("ws/apps/groceries");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(app.join("arti.json")).unwrap()).unwrap();
    assert_eq!(manifest["name"], "groceries", "named by its folder");
    assert_eq!(manifest["icon"], "check");
    for rel in [
        "app.html",
        "README.md",
        "data/items.json",
        "schemas/items.v1.json",
    ] {
        assert!(app.join(rel).is_file(), "{rel}");
    }
    let checked = s.artidir(&["check", "apps/groceries", "--strict", "--json"], "");
    assert_eq!(checked.status.code(), Some(0));
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(
        report["summary"],
        json!({"errors": 0, "warnings": 0, "advisories": 0})
    );

    std::fs::write(
        app.join("data/items.json"),
        "{ \"version\": 1, \"items\": [] } ",
    )
    .unwrap();
    let again = s.artidir(&["scaffold", "board", "apps/groceries"], "");
    assert_eq!(again.status.code(), Some(1), "the target exists");
    assert!(
        text(&again.stderr).contains("exists"),
        "{}",
        text(&again.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(app.join("data/items.json")).unwrap(),
        "{ \"version\": 1, \"items\": [] } ",
        "nothing written over"
    );
    let leftovers: Vec<String> = std::fs::read_dir(s.0.join("ws/apps"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".artidir-tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "no staged folder is left: {leftovers:?}"
    );
}

/// A folder that would hold the new app and is not there yet is named so,
/// with the step that mends it, and nothing is made; one that is there and
/// cannot be opened, such as a file in its place, says that instead.
#[test]
fn scaffold_says_when_the_folder_that_would_hold_it_is_not_there() {
    let s = Scratch::workspace();
    for args in [
        &["scaffold", "list", "apps/none/groceries"][..],
        &["scaffold", "list", "apps/none/groceries", "--dry-run"][..],
    ] {
        let missing = s.artidir(args, "");
        assert_eq!(missing.status.code(), Some(2), "{args:?}");
        assert_eq!(
            text(&missing.stderr),
            "artidir scaffold: apps/none/groceries: the folder that would hold it is not there; make it first\n",
            "{args:?}"
        );
    }
    assert!(!s.0.join("ws/apps/none").exists(), "nothing is made");
    s.file("ws/apps/plain", "a file, not a folder");
    let file = s.artidir(&["scaffold", "list", "apps/plain/groceries"], "");
    assert_eq!(file.status.code(), Some(2));
    assert_eq!(
        text(&file.stderr),
        "artidir scaffold: apps/plain/groceries: the folder that would hold it cannot be opened\n"
    );
}

/// `check` and `scaffold` take a Ref as the other verbs do, and `scaffold`
/// reports as JSON (`spec/cli.md` §1).
/// The shell's answer to each line, over a helper that lives for these
/// lines alone.
fn as_shell(s: &Scratch, lines: &[(&str, Value)]) -> Vec<Value> {
    let mut helper = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio"])
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = helper.stdin.take().unwrap();
    let mut output = BufReader::new(helper.stdout.take().unwrap()).lines();
    let answers = lines
        .iter()
        .enumerate()
        .map(|(id, (method, params))| {
            let line = json!({"as": "shell", "msg": {"jsonrpc": "2.0", "id": id, "method": method, "params": params}});
            writeln!(input, "{line}").unwrap();
            let answer: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
            answer["msg"].clone()
        })
        .collect();
    drop(input);
    assert!(helper.wait().unwrap().success());
    answers
}

/// An app `scaffold` makes where a removed app was given the list is
/// another folder, and is asked again (`spec/capabilities.md` §5).
#[test]
fn scaffold_makes_an_app_asked_again_where_a_removed_app_was_given_a_list() {
    let s = Scratch::workspace();
    s.file("ws/apps/room/app.html", "<p>room</p>\n");
    s.file(
        "ws/apps/room/arti.json",
        r#"{ "arti": 2, "catalog": { "waiting": {} } }"#,
    );
    let consent = || ("artifact.inspect", json!({"ref": "main:apps/room"}));
    let given = as_shell(
        &s,
        &[
            (
                "consent.catalog",
                json!({"ref": "main:apps/room", "name": "waiting", "granted": true}),
            ),
            consent(),
        ],
    );
    assert_eq!(
        given[1]["result"]["contract"]["catalog"][0]["consent"], "granted",
        "{given:?}"
    );
    std::fs::remove_dir_all(s.0.join("ws/apps/room")).unwrap();
    let made = s.artidir(&["scaffold", "room", "main:apps/room"], "");
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    let asked = as_shell(&s, &[consent()]);
    assert_eq!(
        asked[0]["result"]["contract"]["catalog"][0]["consent"], "required",
        "{asked:?}"
    );
}

/// `scaffold` reads no consent record: records that cannot be read stop
/// neither its preview nor its run.
#[test]
fn scaffold_makes_an_app_whatever_the_consent_records() {
    let s = Scratch::workspace();
    s.file("state/consents.json", "{ not json");
    for (args, made) in [
        (&["scaffold", "room", "apps/room", "--dry-run"][..], false),
        (&["scaffold", "room", "apps/room"], true),
    ] {
        let run = s.artidir(args, "");
        assert_eq!(
            run.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&run.stderr)
        );
        assert_eq!(s.0.join("ws/apps/room/app.html").exists(), made, "{args:?}");
    }
}

#[test]
fn check_and_scaffold_take_a_ref_and_scaffold_reports_as_json() {
    let s = Scratch::workspace();
    let checked = s.artidir(&["check", "main:apps/w", "--json"], "");
    assert_eq!(checked.status.code(), Some(0), "{}", text(&checked.stderr));
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(
        report["results"][0]["root"], "main:apps/w",
        "named as given"
    );

    let made = s.artidir(
        &[
            "scaffold",
            "notebook",
            "main:apps/studies",
            "--name",
            "Studies",
            "--json",
        ],
        "",
    );
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    let made: Value = serde_json::from_slice(&made.stdout).unwrap();
    assert_eq!(
        (&made["dest"], &made["template"], &made["created"]),
        (
            &json!("main:apps/studies"),
            &json!("notebook"),
            &json!(true)
        )
    );
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(s.0.join("ws/apps/studies/arti.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["name"], "Studies");
    let again = s.artidir(&["scaffold", "notebook", "main:apps/studies", "--json"], "");
    assert_eq!(again.status.code(), Some(1));
    let again: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(again["error"]["reason"], "exists");
}

/// `adopt` makes a lone page an app where nothing is: the page's bytes are
/// its entry, the page stays, and a page taken by a Ref, a link out of
/// its folder, or a file that is no page are answered as `scaffold`'s are.
#[test]
fn adopt_makes_a_page_an_app_where_nothing_is_and_leaves_the_page() {
    let s = Scratch::workspace();
    let page = "<!doctype html><script>localStorage.n = 1</script>\n";
    s.file("ws/pages/daily.html", page);
    s.file("ws/pages/notes.md", "# notes\n");
    s.file("secret.html", "secret\n");
    std::os::unix::fs::symlink(s.0.join("secret.html"), s.0.join("ws/pages/link.html")).unwrap();
    std::os::unix::fs::symlink("notes.md", s.0.join("ws/pages/notes.html")).unwrap();
    let previewed = s.artidir(
        &["adopt", "pages/daily.html", "apps/daily", "--dry-run"],
        "",
    );
    assert_eq!(
        previewed.status.code(),
        Some(0),
        "{}",
        text(&previewed.stderr)
    );
    assert!(text(&previewed.stdout).starts_with("would create apps/daily/ from pages/daily.html"));
    assert!(!s.0.join("ws/apps/daily").exists());
    let made = s.artidir(&["adopt", "pages/daily.html", "apps/daily"], "");
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    let out = text(&made.stdout);
    assert_eq!(
        out,
        format!(
            "created apps/daily/ from pages/daily.html:\n  app.html  {} bytes\n  arti.json  35 bytes\n",
            page.len()
        )
    );
    let app = s.0.join("ws/apps/daily");
    assert_eq!(std::fs::read_to_string(app.join("app.html")).unwrap(), page);
    assert_eq!(
        std::fs::read_to_string(app.join("arti.json")).unwrap(),
        "{\n  \"arti\": 2,\n  \"name\": \"daily\"\n}\n"
    );
    assert_eq!(
        std::fs::read_to_string(s.0.join("ws/pages/daily.html")).unwrap(),
        page
    );
    let again = s.artidir(
        &[
            "adopt",
            "main:pages/daily.html",
            "main:apps/daily",
            "--json",
        ],
        "",
    );
    assert_eq!(again.status.code(), Some(1), "the target exists");
    let again: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(again["error"]["reason"], "exists");
    let named = s.artidir(
        &[
            "adopt",
            "main:pages/daily.html",
            "main:apps/tasks2",
            "--name",
            "Tasks",
            "--json",
        ],
        "",
    );
    assert_eq!(named.status.code(), Some(0), "{}", text(&named.stderr));
    let named: Value = serde_json::from_slice(&named.stdout).unwrap();
    assert_eq!(
        (&named["page"], &named["dest"], &named["created"]),
        (
            &json!("main:pages/daily.html"),
            &json!("main:apps/tasks2"),
            &json!(true)
        )
    );
    assert_eq!(
        named["files"][0],
        json!({"file": "app.html", "bytes": page.len()})
    );
    for (page, why) in [
        ("pages/notes.md", "the page is not an .html file"),
        ("pages/notes.html", "the page is not an .html file"),
        ("pages/link.html", "the page cannot be read"),
        ("pages/gone.html", "the page cannot be read"),
    ] {
        let refused = s.artidir(&["adopt", page, "apps/x"], "");
        assert_eq!(refused.status.code(), Some(2), "{page}");
        assert!(
            text(&refused.stderr).contains(why),
            "{page}: {}",
            text(&refused.stderr)
        );
    }
    assert!(!s.0.join("ws/apps/x").exists());
}

/// A preview answers what the run would: a folder that would hold the app
/// and is not there is refused by both, and neither writes anything.
#[test]
fn a_scaffold_preview_refuses_what_the_run_refuses() {
    let s = Scratch::workspace();
    for preview in [false, true] {
        let mut args = vec!["scaffold", "blank", "apps/none/yet/app"];
        if preview {
            args.push("--dry-run");
        }
        let out = s.artidir(&args, "");
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
    }
    assert!(!s.0.join("ws/apps/none").exists(), "nothing is written");
}

#[test]
fn scaffold_previews_takes_a_name_and_a_look() {
    let s = Scratch::workspace();
    let preview = s.artidir(&["scaffold", "journal", "apps/days", "--dry-run"], "");
    assert_eq!(preview.status.code(), Some(0));
    let out = text(&preview.stdout);
    assert!(
        out.starts_with("would create apps/days/ from journal"),
        "{out}"
    );
    assert!(
        out.contains("app.html") && out.contains("README.md"),
        "{out}"
    );
    assert!(
        !s.0.join("ws/apps/days").exists(),
        "a preview writes nothing"
    );

    let kit = s.artidir(
        &[
            "scaffold",
            "tracker",
            "apps/habits",
            "--name",
            "Habits",
            "--style",
            "kit",
        ],
        "",
    );
    assert_eq!(kit.status.code(), Some(0), "{}", text(&kit.stderr));
    let app = s.0.join("ws/apps/habits");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(app.join("arti.json")).unwrap()).unwrap();
    assert_eq!(manifest["name"], "Habits");
    let html = std::fs::read_to_string(app.join("app.html")).unwrap();
    assert!(
        html.contains("--color-background-primary"),
        "the house style's tokens"
    );
    assert!(!html.contains("#b4431f"), "not the template's own accent");
    let checked = s.artidir(&["check", "apps/habits", "--strict", "--json"], "");
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(
        report["summary"],
        json!({"errors": 0, "warnings": 0, "advisories": 0})
    );

    for unknown in ["spreadsheet", "folder"] {
        let refused = s.artidir(&["scaffold", unknown, "reading"], "");
        assert_eq!(refused.status.code(), Some(2), "{unknown}");
        assert!(
            text(&refused.stderr).contains(
                "there are blank, list, board, journal, tracker, dashboard, notebook, room\n"
            ),
            "{}",
            text(&refused.stderr)
        );
    }
    assert!(!s.0.join("ws/reading").exists(), "a folder is no template");
    let missing = s.artidir(&["scaffold", "list", "nowhere/at/all"], "");
    assert_eq!(missing.status.code(), Some(2), "its folder must exist");
}
