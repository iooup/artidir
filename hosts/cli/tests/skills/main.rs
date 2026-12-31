//! The worked examples of the artidir skill's tasks in `.agents/skills/artidir/`
//! (decision 33), run through the binary: each is a clean app a task's
//! steps would make, and together they keep one reading list's data through a
//! creation, a change, and a fix.
//!
//! One file for each worked example, and the agent templates and the
//! guides they share; the coding agents' stand-ins are scripts in
//! `stand-ins/`.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "../common/mod.rs"]
mod common;

mod agent_templates;
mod budget_sorter;
mod cloud_brief;
mod guides;
mod inbox_router;
mod library_loans;
mod notebook;
mod outbox_worker;
mod reading;
mod reading_import;
mod run_standin;
mod weekly_review;

use common::{Scratch, repo, text};

/// The reading list the create-app task makes, which the agents' examples
/// fill.
const CREATED: &str = ".agents/skills/artidir/examples/create-app/reading";
/// The agent templates the agents' examples are filled from.
const TEMPLATES: &str = ".agents/skills/artidir/agent-templates";

/// A workspace with an empty `apps/`, and room for machine state.
fn scratch() -> Scratch {
    let s = Scratch::empty("skills");
    std::fs::create_dir_all(s.0.join("ws/apps")).unwrap();
    s
}

/// Every file under `dir`, by its path from `dir`, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy();
                out.insert(rel.replace('\\', "/"), std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// An agent's files outside its `state/` and `runs/`, which artidir-run's
/// digest covers (decision 51): a run of a worked example leaves them as
/// they were, so an agent the companion runs stays as the user enabled it.
fn outside_state(agent: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut all = files(agent);
    all.retain(|rel, _| !rel.starts_with("state/") && !rel.starts_with("runs/"));
    all
}

/// Where [`kept_copy`] keeps its copy of `agent`.
fn copy_of(s: &Scratch, agent: &Path) -> PathBuf {
    s.0.join("companion/copies/0123456789abcdef")
        .join(agent.file_name().unwrap())
}

/// A copy of the agent's folder as artidir-run keeps one and runs it
/// (decision 51): every file but its `state/`, its `runs/`, its
/// `arti.json`, and a `.DS_Store`, in a folder of the agent's own name,
/// with those three a link to the agent's own by its real path. Each
/// worked example runs from it; `run/tests` holds the companion's copy to
/// this shape.
fn kept_copy(s: &Scratch, agent: &Path) -> PathBuf {
    fn walk(from: &Path, to: &Path, top: bool) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            let kind = entry.file_type().unwrap();
            if top && matches!(name.to_str(), Some("state" | "runs" | "arti.json")) {
                continue;
            }
            if name == ".DS_Store" && kind.is_file() {
                continue;
            }
            if kind.is_dir() {
                walk(&entry.path(), &to.join(&name), false);
            } else {
                assert!(kind.is_file(), "{}", entry.path().display());
                std::fs::copy(entry.path(), to.join(&name)).unwrap();
            }
        }
    }
    let copy = copy_of(s, agent);
    let _ = std::fs::remove_dir_all(&copy);
    walk(agent, &copy, true);
    for name in ["state", "runs"] {
        std::fs::create_dir_all(agent.join(name)).unwrap();
    }
    let real = std::fs::canonicalize(agent).unwrap();
    for name in ["state", "runs", "arti.json"] {
        std::os::unix::fs::symlink(real.join(name), copy.join(name)).unwrap();
    }
    copy
}

/// `/bin/sh run/run.sh` of `from`, as each runs: from the copy
/// [`kept_copy`] keeps, told the agent's own folder by its real path, as
/// artidir-run tells a run it starts (`run/README.md`); from the agent's own
/// folder, by hand, told none.
fn run_sh(from: &Path, agent: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("/bin/sh");
    command.arg(from.join("run/run.sh"));
    if from == agent {
        command.env_remove("ARTIDIR_RUN_FOLDER");
    } else {
        command.env("ARTIDIR_RUN_FOLDER", std::fs::canonicalize(agent).unwrap());
    }
    command
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// `artidir check --strict --json` of `dir` finds one app with a valid
/// manifest and no issue at all.
fn assert_clean_app(check: &Output, dir: &str) {
    assert_eq!(
        check.status.code(),
        Some(0),
        "{dir}: {}",
        text(&check.stdout)
    );
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    let artifacts = report["results"][0]["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 1, "{dir}");
    assert_eq!(artifacts[0]["kind"], "app", "{dir}");
    assert_eq!(
        artifacts[0]["manifest"],
        json!({ "arti": 2, "state": "valid" }),
        "{dir}"
    );
    assert_eq!(
        report["summary"],
        json!({ "errors": 0, "warnings": 0, "advisories": 0 }),
        "{dir}: nothing to fix"
    );
}

/// The page `dir/app.html` keeps the patterns every template keeps, which
/// create-app asks an app made from one to keep: what fails in the sandbox
/// stays out, and so does web storage, since its data is files it names
/// with their schemas; saves are guarded, a conflict is offered, the page is
/// dirty until a save succeeds, and what is not saved yet is when the host
/// asks; `<html lang>` names the language of its words; what it hides stays
/// hidden; a list item aligns by its own direction; and an error it
/// reports, it shows and passes to `console.error` by the templates' one
/// `fail()`, so that `artidir logs` hears of it.
fn assert_keeps_the_templates_patterns(dir: &str) {
    let entry = std::fs::read_to_string(repo().join(dir).join("app.html")).unwrap();
    for sandboxed in [
        "<form",
        "localStorage",
        "indexedDB",
        "document.cookie",
        "alert(",
        "window.open",
    ] {
        assert!(!entry.contains(sandboxed), "{dir}: {sandboxed}");
    }
    for pattern in [
        "artidir.save(",
        "\"conflict\"",
        "artidir.setDirty(",
        "artidir.onChange(",
        "artidir.onTeardown(",
    ] {
        assert!(
            entry.contains(pattern),
            "{dir} keeps the template's {pattern}"
        );
    }
    let html = entry.split_once("<html").expect("an html element").1;
    let html = &html[..html.find('>').unwrap()];
    let lang = html
        .split_once(" lang=\"")
        .map(|(_, value)| &value[..value.find('"').unwrap()]);
    assert!(
        lang.is_some_and(|lang| !lang.is_empty()),
        "{dir}: <html{html}> names the language of its words"
    );
    let rules: String = entry.split_whitespace().collect();
    assert!(
        rules.contains("[hidden]{display:none!important;}"),
        "{dir}: what the page hides stays hidden"
    );
    if entry.contains("make(\"li\"") || entry.contains("<li") {
        assert!(
            rules.contains("li{text-align:start;}"),
            "{dir}: a list item aligns by its own direction"
        );
    }
    let template = std::fs::read_to_string(repo().join("templates/board/app.html")).unwrap();
    let fail = template
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("const fail = "))
        .expect("the templates' fail()");
    assert!(entry.contains(fail), "{dir}: the templates' {fail}");
    for line in entry.lines().filter(|line| line.contains(".reason + \")")) {
        assert!(
            line.contains("fail("),
            "{dir}: an error it reports reaches `artidir logs`: {}",
            line.trim()
        );
    }
}

/// The cards of each shelf of a reading list's `data/board.json`.
fn shelves(board: &Value) -> Vec<(String, Vec<Value>)> {
    board["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap().to_owned(),
                c["cards"].as_array().unwrap().clone(),
            )
        })
        .collect()
}

/// Copies the folder `from` in the repository to `to`.
fn copy_dir(from: &Path, to: &Path) {
    for (rel, bytes) in files(from) {
        let path = to.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

/// A template's card once its schedule is installed, as the templates'
/// README's step 5 changes it: the runner names the schedule.
fn installed(card: &str) -> String {
    card.replace("by hand: sh run/run.sh", "launchd: run/run.sh {{WHEN}}")
}

/// The first fenced JSON block of `text`, parsed.
fn first_json_block(text: &str) -> Value {
    let start = text.find("```json\n").expect("a JSON block") + "```json\n".len();
    let end = start + text[start..].find("```").expect("its end");
    let block: String = text[start..end]
        .lines()
        .map(str::trim_start)
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&block).unwrap()
}

/// The agent in `agents/<folder>` as artidir's Agents section reads it:
/// `catalog.agents` from the core over the helper channel, as the shell.
fn agent_state(s: &Scratch, folder: &str) -> Value {
    use std::io::{BufRead, BufReader, Write};
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio", "--source"])
        .arg(format!("main={}", s.0.join("ws").display()))
        .arg("--state")
        .arg(s.0.join("state"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let request = json!({ "as": "shell", "msg": { "jsonrpc": "2.0", "id": 1, "method": "catalog.agents", "params": {} } });
    writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
    let reply: Value = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .find(|reply: &Value| reply["msg"]["id"] == 1)
        .unwrap();
    assert!(child.wait().unwrap().success());
    let agents = reply["msg"]["result"]["agents"].as_array().unwrap();
    agents
        .iter()
        .find(|a| a["ref"] == format!("main:agents/{folder}"))
        .unwrap_or_else(|| panic!("{folder} in {reply}"))
        .clone()
}
