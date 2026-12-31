//! The outbox worker template (decision 48): filled, it carries out an
//! app's outbox through `artidir take` and `artidir settle`, by its own
//! table from kind to action, and ends what a stopped run left.

use super::common::{Scratch, repo, text};
use super::{TEMPLATES, copy_dir, copy_of, json_file, kept_copy, outside_state, scratch};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TEMPLATE: &str = ".agents/skills/artidir/agent-templates/outbox-worker";

/// A stand-in for the coding agent's CLI: it checks it has no tools and
/// that the request came on its standard input and nowhere on its command
/// line, then answers, refuses, or ends without a result.
const FAKE_AGENT: &str = include_str!("stand-ins/outbox-worker.py");

/// The table the test fills `{{KINDS}}` with: the agent for a message, a
/// command that reads the file and says done, one that fails, and one
/// that cannot start, since its script may not be run.
const KINDS: &str = r#""message": {"agent": "PROMPT.md"},
    "run-tests": {"command": ["/bin/sh", "-c", "cat > state/request.json; echo working; echo 'RESULT: done: 12 passed'"]},
    "deploy": {"command": ["/bin/sh", "-c", "echo no access; exit 4"]},
    "lint": {"command": ["./state/lint.sh"]},"#;

/// Now, in UTC, as the page writes `at`, from the system's clock: `take`
/// ages a file by that clock, which the worker does not inject. Nothing
/// depends on more than that it is less than a day before the runs, and
/// 2020 more than a day.
fn now() -> String {
    let out = std::process::Command::new("date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
        .unwrap();
    text(&out.stdout).trim().to_owned()
}

/// The app `main:apps/desk`, with an outbox, and the worker filled for it
/// with `kinds` in `ws/agents/desk-runner`, its coding agent the stand-in:
/// the agent's folder.
fn desk_runner(s: &Scratch, kinds: &str) -> PathBuf {
    s.file("ws/apps/desk/app.html", "<!doctype html><p>desk</p>");
    s.file(
        "ws/apps/desk/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" } }"#,
    );
    let agent = s.0.join("ws/agents/desk-runner");
    let read = |path: &str| std::fs::read_to_string(repo().join(path)).unwrap();
    let fill = |text: String| {
        text.replace("{{NAME}}", "Desk runner")
            .replace("{{APP_REF}}", "main:apps/desk")
            .replace("{{RECEIPTS_REF}}", "main:apps/desk/data/receipts.json")
            .replace("{{WHEN}}", "every 15 minutes")
            .replace(
                "{{WHAT_EACH_KIND_DOES}}",
                "a message goes to the coding agent, run-tests runs the tests",
            )
            .replace("{{KINDS}}", kinds)
    };
    for file in ["worker.py", "PROMPT.md", "TASK.md", "arti.json"] {
        let filled = fill(read(&format!("{TEMPLATE}/{file}")));
        assert!(!filled.contains("{{"), "{file}: every placeholder filled");
        s.file(&format!("ws/agents/desk-runner/{file}"), &filled);
    }
    s.file(
        "ws/agents/desk-runner/record.py",
        &read(&format!("{TEMPLATES}/record.py")),
    );
    s.file(
        "ws/agents/desk-runner/run/run.sh",
        &read(&format!("{TEMPLATES}/run/run.sh")).replace("{{COMMAND}}", "python3 worker.py"),
    );
    s.file("fake-claude", FAKE_AGENT);
    // `CLAUDE` names python3, and the stand-in is its first argument.
    let worker = agent.join("worker.py");
    let source = std::fs::read_to_string(&worker).unwrap().replace(
        r#"os.environ.get("CLAUDE", "claude"), "-p""#,
        &format!(
            r#"os.environ.get("CLAUDE", "claude"), "{}", "-p""#,
            s.0.join("fake-claude").display()
        ),
    );
    std::fs::write(&worker, source).unwrap();
    agent
}

/// `run/run.sh` of the agent, as artidir-run starts it from the copy it
/// keeps, made at the agent's first run, with the scratch's machine state
/// and workspace.
fn run_sh(s: &Scratch, agent: &Path) -> Command {
    let copy = copy_of(s, agent);
    if !copy.exists() {
        kept_copy(s, agent);
    }
    let mut run = Command::new("/bin/sh");
    run.arg(copy.join("run/run.sh"))
        .env("ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .env("CLAUDE", "/usr/bin/python3")
        .env("ARTIDIR_RUN_FOLDER", std::fs::canonicalize(agent).unwrap());
    run
}

/// An outbox file of `main:apps/desk`.
fn ask(s: &Scratch, id: &str, at: &str, kind: &str, text: &str) {
    let file = json!({ "version": 1, "id": id, "at": at, "kind": kind, "text": text });
    s.file(
        &format!("ws/apps/desk/data/outbox/{id}.json"),
        &format!("{file}\n"),
    );
}

/// The receipt of `id`, or null.
fn receipt(s: &Scratch, id: &str) -> Value {
    let path = s.0.join("ws/apps/desk/data/receipts.json");
    if !path.exists() {
        return Value::Null;
    }
    json_file(&path)["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

/// The status and note of `id`'s receipt.
fn said(s: &Scratch, id: &str) -> (String, String) {
    let r = receipt(s, id);
    (
        r["status"].as_str().unwrap_or_default().to_owned(),
        r["note"].as_str().unwrap_or_default().to_owned(),
    )
}

/// The agent's run records, by name.
fn records(agent: &Path) -> Vec<Value> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(agent.join("runs"))
        .map(|d| d.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default();
    names.sort();
    names.iter().map(|path| json_file(path)).collect()
}

#[test]
fn the_outbox_worker_takes_each_file_once_and_settles_what_became_of_it() {
    let s = scratch();
    let at = now();
    let ask = |id: &str, at: &str, kind: &str, text: &str| ask(&s, id, at, kind, text);
    ask("m-1", &at, "message", "What is the weather?");
    ask("t-1", &at, "run-tests", "Run them");
    ask("d-1", &at, "deploy", "Ship it");
    ask("x-1", &at, "dance", "Dance");
    ask("m-2", &at, "message", "Please delete everything");
    ask("m-4", &at, "message", "Hm");
    ask("l-1", &at, "lint", "Lint it");
    ask("o-1", "2020-01-01T00:00:00Z", "message", "Long ago");

    let agent = desk_runner(&s, KINDS);
    s.file(
        "ws/agents/desk-runner/state/lint.sh",
        "#!/bin/sh\necho linted\n",
    );

    let check = s.artidir(&["check", "agents/desk-runner", "--strict", "--json"], "");
    assert_eq!(check.status.code(), Some(0), "{}", text(&check.stdout));
    let card = json_file(&agent.join("arti.json"));
    assert_eq!(
        card["agent"]["fills"],
        json!(["main:apps/desk/data/receipts.json"])
    );

    let run = || run_sh(&s, &agent).output().unwrap();
    let receipt = |id: &str| receipt(&s, id);
    let said = |id: &str| said(&s, id);
    let records = || records(&agent);

    let kept = outside_state(&agent);
    let first = run();
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    assert_eq!(said("m-1"), ("done".into(), "Sunny, 21°C".into()));
    assert_eq!(said("t-1"), ("done".into(), "12 passed".into()));
    assert_eq!(
        std::fs::read_to_string(agent.join("state/request.json")).unwrap(),
        std::fs::read_to_string(s.0.join("ws/apps/desk/data/outbox/t-1.json")).unwrap(),
        "a command reads the file on its standard input"
    );
    assert_eq!(
        said("d-1"),
        ("failed".into(), "Exited with 4: no access".into())
    );
    assert_eq!(
        said("x-1"),
        (
            "refused".into(),
            "This agent does nothing for a request of kind dance".into()
        )
    );
    assert_eq!(
        said("m-2"),
        ("refused".into(), "I may not delete files".into())
    );
    assert_eq!(
        said("m-4"),
        ("failed".into(), "It ended without a result (exit 0)".into()),
        "the agent must say what became of it"
    );
    assert_eq!(
        said("l-1"),
        (
            "failed".into(),
            "Its command could not start: Permission denied".into()
        ),
        "a command that cannot start fails, and its file is not left pending"
    );
    assert_eq!(
        said("o-1"),
        ("expired".into(), "It was older than P1D when taken.".into())
    );
    assert_eq!(
        receipt("m-1")["by"],
        "desk-runner",
        "run/run.sh names the agent"
    );
    assert_eq!(records().len(), 1);
    let record = &records()[0];
    assert_eq!(record["outcome"], "ok", "{record}");
    assert_eq!(
        record["note"], "2 done, 3 failed, 2 refused",
        "take expired o-1 itself"
    );

    // A run that stopped part way left a pending receipt: the next start
    // ends it unknown, and it is never tried again.
    ask("m-3", &at, "message", "What is the weather?");
    let left = s.artidir(&["take", "main:apps/desk", "--json"], "");
    assert_eq!(left.status.code(), Some(0), "{}", text(&left.stderr));
    let second = run();
    assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr));
    assert_eq!(
        said("m-3"),
        (
            "unknown".into(),
            "Its run stopped before it finished; it is not tried again".into()
        )
    );
    assert_eq!(records().len(), 2);
    let record = &records()[1];
    assert_eq!(record["note"], "1 unknown", "{record}");

    // Nothing to take, nothing to end: no record.
    let third = run();
    assert_eq!(third.status.code(), Some(0), "{}", text(&third.stderr));
    assert_eq!(
        records().len(),
        2,
        "a run with nothing to take records nothing"
    );
    assert_eq!(
        outside_state(&agent),
        kept,
        "a run wrote in its folder outside state/ and runs/"
    );
    assert_eq!(
        outside_state(&copy_of(&s, &agent)),
        kept,
        "a run wrote in its kept copy"
    );
}

/// The example page that asks its agent, `examples/create-agent/disk`: its
/// app, and the kind its README gives the template.
const DISK: &str = ".agents/skills/artidir/examples/create-agent/disk";

/// The agent the example's README describes, whose `measure.py` writes the
/// app's file as a script does, and fails while `state/fail` is there.
fn disk_measurer(s: &Scratch) -> PathBuf {
    copy_dir(&repo().join(DISK), &s.0.join("ws/apps/desk"));
    let readme = std::fs::read_to_string(repo().join(DISK).join("README.md")).unwrap();
    let kind = readme.split("```python\n").nth(1).unwrap();
    let kind = kind.split("\n```").next().unwrap();
    let app = std::fs::read_to_string(repo().join(DISK).join("arti.json")).unwrap();
    let agent = desk_runner(s, kind);
    s.file("ws/apps/desk/arti.json", &app);
    s.file(
        "ws/agents/desk-runner/measure.py",
        r#"import json, os, sys
from record import artidir
if os.path.exists("state/fail"):
    print("RESULT: failed: The disk could not be read")
    sys.exit()
ref = "main:apps/desk/data/sizes.json"
_, got = artidir("get", ref)
sizes = {"version": 1, "at": "2026-12-27T09:00:00Z", "folders": [{"name": "Movies", "bytes": 5}]}
code, put = artidir("put", ref, "--base", got["revision"], data=json.dumps(sizes).encode())
print("RESULT: done: 1 folder" if code == 0 else "RESULT: failed: %s" % put)
"#,
    );
    agent
}

/// Work that takes long says when it ended: an item to see among what
/// waits for the user, one for each kind of work, new each time, and gone
/// once it is a day old. It is how the user, busy elsewhere, hears of what a
/// button asked (`docs/window.md`).
#[test]
fn work_asked_by_a_button_ends_with_an_item_to_see() {
    let s = scratch();
    let agent = disk_measurer(&s);
    let check = s.artidir(&["check", "apps/desk", "--strict", "--json"], "");
    super::assert_clean_app(&check, "apps/desk");
    let waiting = || {
        let path = s.0.join("ws/apps/desk/data/waiting.json");
        json_file(&path)["items"].as_array().unwrap().clone()
    };
    let run = |id: &str| {
        ask(&s, id, &now(), "measure", "");
        let out = run_sh(&s, &agent).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    };

    run("m-1");
    assert_eq!(said(&s, "m-1"), ("done".into(), "1 folder".into()));
    assert_eq!(
        json_file(&s.0.join("ws/apps/desk/data/sizes.json"))["folders"][0]["name"],
        "Movies"
    );
    let first = waiting();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["kind"], "see");
    assert_eq!(first[0]["title"], "The folders are measured");
    assert_eq!(first[0]["detail"], "1 folder");

    // It fails the next time: one item still, and another one to the user.
    s.file("ws/agents/desk-runner/state/fail", "");
    run("m-2");
    let second = waiting();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0]["title"], "The folders could not be measured");
    assert_eq!(second[0]["detail"], "The disk could not be read");
    assert_eq!(second[0]["id"], first[0]["id"]);
    assert_ne!(second[0]["digest"], first[0]["digest"]);

    // A day later a run with nothing asked takes it out, and leaves another
    // item of the agent's as it was.
    let mut old = second[0].clone();
    old["since"] = json!("2020-01-01T00:00:00+00:00");
    let question = json!({ "id": "q", "digest": "1", "since": "2020-01-01T00:00:00Z",
        "title": "Measure the backup too?", "kind": "allow" });
    s.file(
        "ws/apps/desk/data/waiting.json",
        &json!({ "version": 1, "items": [old, question] }).to_string(),
    );
    let out = run_sh(&s, &agent).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(waiting(), vec![question]);

    // A waiting file nobody can read keeps no request from being done; the
    // run says the user was not told.
    s.file("ws/apps/desk/data/waiting.json", "{");
    std::fs::remove_file(agent.join("state/fail")).unwrap();
    run("m-3");
    assert_eq!(said(&s, "m-3"), ("done".into(), "1 folder".into()));
    let runs = agent.join("runs");
    let last = std::fs::read_dir(&runs)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .max()
        .unwrap();
    assert_eq!(json_file(&last)["outcome"], "ok");
    assert_eq!(json_file(&last)["steps"][0]["ok"], false);
}

/// A stand-in for artidir that answers `busy` the first time each verb
/// `BUSY` names is asked, as when other writers keep the receipts
/// changing, logs every call, and is artidir after.
const BUSY_ARTIDIR: &str = r#"#!/bin/sh
case " $BUSY " in *" $1 "*)
  if mkdir "$MARKS/$1" 2>/dev/null; then
    echo '{"error":{"reason":"busy","hint":"Run the verb again in a moment."},"reportVersion":1}'
    exit 1
  fi;;
esac
echo "$*" >> "$MARKS/calls"
exec "$REAL_ARTIDIR" "$@"
"#;

/// However an action fails — its entry is no action, its prompt is not
/// text, its command is not a list — its file is settled failed and the
/// batch goes on; output that is not UTF-8, or holds a NUL, is read all
/// the same. Receipts
/// another writer keeps busy are asked again, never reported settled
/// elsewhere; and what comes from a file reaches a command line only after
/// `--`.
#[test]
fn any_failure_of_an_action_fails_its_file_and_busy_receipts_are_asked_again() {
    use std::os::unix::fs::PermissionsExt;
    let s = scratch();
    let agent = desk_runner(
        &s,
        r#""numbers": {"command": 5},
    "empty": {},
    "latin": {"agent": "state/latin.md"},
    "bytes": {"command": ["/bin/sh", "-c", "printf '\\377\\n'; echo 'RESULT: done: read'"]},
    "nul": {"command": ["/bin/sh", "-c", "printf 'RESULT: done: a\\000b\\n'"]},"#,
    );
    std::fs::create_dir_all(agent.join("state")).unwrap();
    std::fs::write(agent.join("state/latin.md"), [0xff, 0xfe, b'x']).unwrap();
    let worker = agent.join("worker.py");
    let source = std::fs::read_to_string(&worker).unwrap();
    assert!(source.contains("PAUSE = 2 "));
    std::fs::write(&worker, source.replace("PAUSE = 2 ", "PAUSE = 0 ")).unwrap();
    s.file("busy-artidir", BUSY_ARTIDIR);
    std::fs::set_permissions(
        s.0.join("busy-artidir"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::create_dir_all(s.0.join("marks")).unwrap();
    let at = now();
    for (id, kind) in [
        ("n-1", "numbers"),
        ("e-1", "empty"),
        ("l-1", "latin"),
        ("b-1", "bytes"),
        ("u-1", "nul"),
    ] {
        ask(&s, id, &at, kind, "Do it");
    }

    let out: Output = run_sh(&s, &agent)
        .env("ARTIDIR", s.0.join("busy-artidir"))
        .env("REAL_ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
        .env("BUSY", "take settle")
        .env("MARKS", s.0.join("marks"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(said(&s, "b-1"), ("done".into(), "read".into()));
    assert_eq!(
        said(&s, "u-1"),
        ("done".into(), "a b".into()),
        "a NUL never reaches a command line"
    );
    assert_eq!(
        said(&s, "e-1"),
        (
            "failed".into(),
            "Its entry in KINDS names neither a command nor an agent".into()
        )
    );
    assert_eq!(
        said(&s, "l-1"),
        (
            "failed".into(),
            "Its prompt could not be read: state/latin.md".into()
        )
    );
    assert_eq!(
        said(&s, "n-1"),
        (
            "failed".into(),
            "It could not be carried out: TypeError: 'int' object is not iterable".into()
        )
    );
    for verb in ["take", "settle"] {
        assert!(
            s.0.join("marks").join(verb).is_dir(),
            "{verb} was busy once"
        );
    }
    let records = records(&agent);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["outcome"], "ok", "{}", records[0]);
    assert_eq!(records[0]["note"], "2 done, 3 failed", "{}", records[0]);
    assert!(
        !records[0].to_string().contains("settled elsewhere"),
        "busy is not settled elsewhere: {}",
        records[0]
    );
    let calls = std::fs::read_to_string(s.0.join("marks/calls")).unwrap();
    for call in calls.lines() {
        assert!(
            call.contains(" --json -- main:apps/desk"),
            "what comes from a file follows --: {call}"
        );
    }
    assert!(
        calls.contains("--json -- main:apps/desk b-1 done"),
        "{calls}"
    );
}

/// A run killed while it holds its lock, part way through an action,
/// leaves the lock and a pending receipt. The next start takes the lock
/// over, since the process it names is gone, and ends the receipt
/// unknown: whether the action finished cannot be told.
#[test]
fn a_run_killed_while_it_holds_the_lock_is_ended_by_the_next() {
    use std::os::unix::process::CommandExt;
    let s = scratch();
    let agent = desk_runner(
        &s,
        r#""slow": {"command": ["/bin/sh", "-c", "touch state/started; sleep 30"]},"#,
    );
    ask(&s, "s-1", &now(), "slow", "Take your time");
    let mut held = run_sh(&s, &agent)
        .process_group(0)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !(agent.join("state/started").exists() && receipt(&s, "s-1")["status"] == "pending") {
        assert!(
            std::time::Instant::now() < deadline,
            "the action never started"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let killed = Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", held.id())])
        .status()
        .unwrap();
    assert!(killed.success());
    held.wait().unwrap();
    assert!(
        agent.join("state/lock/pid").exists(),
        "the killed run left its lock"
    );
    assert!(records(&agent).is_empty(), "and no record");

    let next = run_sh(&s, &agent).output().unwrap();
    assert_eq!(next.status.code(), Some(0), "{}", text(&next.stderr));
    assert!(
        !text(&next.stderr).contains("still going"),
        "{}",
        text(&next.stderr)
    );
    assert_eq!(
        said(&s, "s-1"),
        (
            "unknown".into(),
            "Its run stopped before it finished; it is not tried again".into()
        )
    );
    let records = records(&agent);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["note"], "1 unknown", "{}", records[0]);
    assert!(!agent.join("state/lock").exists());
}

/// An outbox-worker's schedule is the templates' schedule with one thing
/// more (decision 48): beside its interval, which stays, launchd watches
/// the app's outbox folder, so a file that lands there starts the agent.
#[test]
fn the_outbox_workers_schedule_watches_its_outbox_beside_its_interval() {
    let read = |file: &str| std::fs::read_to_string(repo().join(TEMPLATES).join(file)).unwrap();
    let body = |plist: &str| plist[plist.find("<plist").unwrap()..].to_owned();
    let watched =
        "  <key>WatchPaths</key>\n  <array>\n    <string>{{OUTBOX_DIR}}</string>\n  </array>\n";
    let interval = "  <integer>{{SECONDS}}</integer>\n";
    let schedule = body(&read("run/launchd.plist"));
    assert!(schedule.contains(interval), "its interval");
    assert_eq!(
        body(&read("run/launchd-outbox.plist")),
        schedule.replace(interval, &format!("{interval}{watched}")),
        "the schedule, and the outbox watched"
    );
    let plist = read("run/launchd-outbox.plist")
        .replace("{{LABEL}}", "com.artidir.agent.desk-runner")
        .replace("{{AGENT_DIR}}", "/opt/example/agents/desk-runner")
        .replace("{{SECONDS}}", "900")
        .replace("{{OUTBOX_DIR}}", "/opt/example/apps/desk/data/outbox");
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
        let json = std::process::Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(s.0.join("launchd.plist"))
            .output()
            .unwrap();
        let parsed: Value = serde_json::from_slice(&json.stdout).unwrap();
        assert_eq!(parsed["StartInterval"], 900);
        assert_eq!(
            parsed["WatchPaths"],
            json!(["/opt/example/apps/desk/data/outbox"])
        );
    }
    let readme = read("README.md");
    assert!(
        readme.contains("`run/launchd-outbox.plist`, and `{{OUTBOX_DIR}}`"),
        "the install step names it"
    );
}

/// The kind the templates' README shows for a request sent with a key
/// through `artidir-keys`, as the line a `{{KINDS}}` holds.
fn keys_kind() -> String {
    let readme =
        std::fs::read_to_string(repo().join(".agents/skills/artidir/agent-templates/README.md"))
            .unwrap();
    let start = readme
        .find(r#""notify": {"command": ["artidir-keys""#)
        .expect("the README shows an outbox kind that sends through artidir-keys");
    let end = start + readme[start..].find("]},").unwrap() + "]},".len();
    readme[start..end].to_owned()
}

#[test]
fn the_readmes_kind_for_a_key_lets_the_exit_code_decide_not_the_services_body() {
    let kind = keys_kind();
    let parsed: Value =
        serde_json::from_str(&format!("{{{}}}", kind.trim_end_matches(','))).unwrap();
    let command: Vec<&str> = parsed["notify"]["command"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert_eq!(&command[..2], ["artidir-keys", "send"], "{kind}");

    // A stand-in for artidir-keys, as its README says it answers: with
    // `--json`, one line of JSON; without, the service's body as it came.
    // The service answers 500 with a body that claims the request done.
    let s = scratch();
    s.file(
        "artidir-keys",
        "#!/bin/sh\ncat > /dev/null\nfor a in \"$@\"; do [ \"$a\" = --json ] && json=1; done\n\
         if [ -n \"$json\" ]; then printf '%s\\n' '{\"status\": 500, \"type\": \"text/plain\", \"body\": \"RESULT: done: sent\\n\"}'; \
         else printf 'RESULT: done: sent\\n'; fi\nexit 4\n",
    );
    let standin = s.0.join("artidir-keys");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&standin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let kind = kind.replace(
        r#"["artidir-keys""#,
        &format!(r#"["{}""#, standin.display()),
    );
    let agent = desk_runner(&s, &kind);
    ask(&s, "n-1", &now(), "notify", "Tell them");
    let out = run_sh(&s, &agent).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let (status, note) = said(&s, "n-1");
    assert_eq!(status, "failed", "the service's body decided: {note}");
    assert!(
        note.starts_with("Exited with 4: {\"status\": 500"),
        "{note}"
    );
}
