//! The helper channel of `spec/api.md` §1, driven through the binary over
//! the real core.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

mod common;

use common::Scratch;

/// A source, `main`, with one app and a file, and room for machine state.
fn scratch() -> Scratch {
    let s = Scratch::empty("helper");
    s.file("main/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file("main/apps/w/data/a.json", "{}\n");
    s.file("main/a.md", "hello\n");
    s
}

fn exchange(s: &Scratch, lines: &[Value]) -> Vec<Value> {
    let source = format!("main={}", s.0.join("main").display());
    let state = s.0.join("state");
    helper(
        &[
            "--source".as_ref(),
            source.as_ref(),
            "--state".as_ref(),
            state.as_os_str(),
        ],
        lines,
    )
}

/// Runs `artidir core --stdio` with `args`, sends `lines`, and returns the
/// replies in id order once it exits.
fn helper(args: &[&std::ffi::OsStr], lines: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn artidir core --stdio");
    let mut stdin = child.stdin.take().expect("stdin");
    for line in lines {
        writeln!(stdin, "{line}").expect("write envelope");
    }
    drop(stdin); // the helper exits when its input closes
    let mut replies: Vec<Value> = BufReader::new(child.stdout.take().expect("stdout"))
        .lines()
        .map(|l| serde_json::from_str(&l.expect("line")).expect("reply is JSON"))
        .collect();
    assert!(child.wait().expect("wait").success());
    replies.sort_by_key(|r| r["msg"]["id"].as_u64().unwrap_or(0));
    replies
}

fn request(principal: &str, id: u64, method: &str, params: Value) -> Value {
    json!({ "as": principal, "msg": { "jsonrpc": "2.0", "id": id, "method": method, "params": params } })
}

/// A helper or a device listener that cannot start says why on standard
/// error, as `artidir core: <why>`, and exits 3, whatever kept it from
/// starting. That line is the last: the desktop app keeps the last line
/// before the exit as why, so no `hint: ` line follows it, though machine
/// state that cannot be opened has one for the other verbs.
#[test]
fn a_helper_that_cannot_start_says_why_and_exits_3() {
    let s = scratch();
    let state = s.0.join("state");
    let main = format!("main={}", s.0.join("main").display());
    let blocked = s.0.join("main/a.md");
    let cases: [(&[&str], Option<&std::path::Path>, &str); 6] = [
        (&["main"], Some(&state), "a source is id=path, not \"main\""),
        (&["Main=x"], Some(&state), "not a source id: \"Main\""),
        (
            &[&main, &main],
            Some(&state),
            "two sources are named \"main\"",
        ),
        (
            &[&main],
            Some(&blocked),
            "the machine-state folder cannot be opened",
        ),
        (&[&main], None, "no home folder for machine state"),
        (&[], Some(&state), "no home folder for the workspace"),
    ];
    let runs: [&[&str]; 2] = [&["--stdio"], &["--listen", "127.0.0.1:0"]];
    for ((sources, state, said), run) in cases
        .into_iter()
        .flat_map(|case| runs.map(move |run| (case, run)))
    {
        let mut command = Command::new(env!("CARGO_BIN_EXE_artidir"));
        command
            .arg("core")
            .args(run)
            .env_remove("HOME")
            .env_remove("ARTIDIR_STATE_DIR")
            .env_remove("ARTIDIR_WORKSPACE");
        for source in sources {
            command.args(["--source", source]);
        }
        if let Some(state) = state {
            command.arg("--state").arg(state);
        }
        let out = command
            .stdin(Stdio::null())
            .output()
            .expect("run the helper");
        assert_eq!(out.status.code(), Some(3), "{said} {run:?}");
        assert!(out.stdout.is_empty(), "{said} {run:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!("artidir core: {said}\n"),
            "{run:?}"
        );
    }
}

#[test]
fn replies_are_addressed_to_the_requesting_principal() {
    let s = scratch();
    let replies = exchange(
        &s,
        &[
            request("shell", 1, "core.hello", json!({})),
            request("shell", 2, "file.read", json!({ "ref": "main:a.md" })),
        ],
    );
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["to"], "shell");
    assert_eq!(replies[0]["msg"]["result"]["apiVersion"], 1);
    assert_eq!(
        replies[0]["msg"]["result"]["limits"]["ReadMaxBytes"],
        52_428_800
    );
    assert_eq!(replies[1]["msg"]["result"]["content"], "hello\n");
    assert!(
        !replies[1].to_string().contains(&s.0.display().to_string()),
        "no native path"
    );
}

#[test]
fn an_unknown_principal_is_forbidden_and_notifications_get_no_reply() {
    let s = scratch();
    let replies = exchange(
        &s,
        &[
            request("mallory", 1, "core.hello", json!({})),
            request("g-0000000000000000", 2, "core.hello", json!({})),
            json!({ "as": "shell", "msg": { "jsonrpc": "2.0", "method": "core.hello" } }),
            request("shell", 3, "no.such", json!({})),
            json!("not an envelope"),
        ],
    );
    let by_id = |id: u64| replies.iter().find(|r| r["msg"]["id"] == id).unwrap();
    assert_eq!(by_id(1)["to"], "shell");
    assert_eq!(by_id(1)["msg"]["error"]["data"]["reason"], "forbidden");
    assert_eq!(
        by_id(2)["msg"]["error"]["data"]["reason"],
        "forbidden",
        "no such instance"
    );
    assert_eq!(by_id(3)["msg"]["error"]["data"]["reason"], "unknown_method");
    let invalid: Vec<&Value> = replies
        .iter()
        .filter(|r| r["msg"]["id"].is_null())
        .collect();
    assert_eq!(invalid.len(), 1);
    assert_eq!(
        invalid[0]["msg"]["error"]["data"]["reason"],
        "invalid_request"
    );
    assert_eq!(replies.len(), 4, "the notification got no reply");
}

#[test]
fn a_guest_opened_on_the_channel_calls_as_its_instance_until_closed() {
    let s = scratch();
    // Open first, alone, to learn the instance id.
    let opened = exchange(
        &s,
        &[request(
            "shell",
            1,
            "guest.open",
            json!({ "ref": "main:apps/w" }),
        )],
    );
    assert!(
        opened[0]["msg"]["result"]["instance"]
            .as_str()
            .unwrap()
            .starts_with("g-")
    );
    // Instances do not outlive the helper: the id means nothing to a new one.
    let instance = opened[0]["msg"]["result"]["instance"].as_str().unwrap();
    let later = exchange(&s, &[request(instance, 1, "core.hello", json!({}))]);
    assert_eq!(later[0]["msg"]["error"]["data"]["reason"], "forbidden");
}

#[test]
fn a_guest_saves_through_the_channel() {
    let s = scratch();
    let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio", "--source"])
        .arg(format!("main={}", s.0.join("main").display()))
        .arg("--state")
        .arg(s.0.join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut ask = |line: Value| -> Value {
        writeln!(stdin, "{line}").unwrap();
        serde_json::from_str(&stdout.next().unwrap().unwrap()).unwrap()
    };
    let opened = ask(request(
        "shell",
        1,
        "guest.open",
        json!({ "ref": "main:apps/w" }),
    ));
    let instance = opened["msg"]["result"]["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = ask(request(
        &instance,
        2,
        "tool.call",
        json!({ "name": "arti_read", "arguments": { "app": "main:apps/w", "file": "data/a.json" } }),
    ));
    assert_eq!(read["to"], instance.as_str());
    let base = read["msg"]["result"]["revision"].clone();
    let saved = ask(request(
        &instance,
        3,
        "tool.call",
        json!({ "name": "arti_save", "arguments": { "app": "main:apps/w", "file": "data/a.json", "data": { "n": 1 }, "baseRevision": base } }),
    ));
    assert!(saved["msg"]["result"]["revision"].is_string(), "{saved}");
    assert_eq!(
        std::fs::read_to_string(s.0.join("main/apps/w/data/a.json")).unwrap(),
        "{\n  \"n\": 1\n}\n"
    );
    let closed = ask(request(
        "shell",
        4,
        "guest.close",
        json!({ "instance": instance }),
    ));
    assert_eq!(closed["msg"]["result"], json!({}));
    let after = ask(request(&instance, 5, "core.hello", json!({})));
    assert_eq!(
        after["msg"]["error"]["data"]["reason"], "forbidden",
        "closed at once"
    );
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn notifications_reach_the_shell_and_each_open_guest_as_addressed_lines() {
    let s = scratch();
    let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio", "--source"])
        .arg(format!("main={}", s.0.join("main").display()))
        .arg("--state")
        .arg(s.0.join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn artidir core --stdio");
    let mut stdin = child.stdin.take().expect("stdin");
    let (sent, lines) = std::sync::mpsc::channel::<Value>();
    let stdout = child.stdout.take().expect("stdout");
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let _ = sent.send(serde_json::from_str(&line.expect("line")).expect("JSON"));
        }
    });
    let next = || {
        lines
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("a line")
    };
    let mut send = |line: Value| writeln!(stdin, "{line}").expect("write");

    send(request(
        "shell",
        1,
        "watch.subscribe",
        json!({ "refs": ["main:a.md"] }),
    ));
    let subscribed = next();
    assert_eq!(subscribed["msg"]["result"]["generation"], 0);
    send(request(
        "shell",
        2,
        "guest.open",
        json!({ "ref": "main:apps/w" }),
    ));
    let instance = next()["msg"]["result"]["instance"]
        .as_str()
        .expect("an instance")
        .to_owned();
    send(request(
        &instance,
        3,
        "watch.subscribe",
        json!({ "refs": ["main:apps/w/data/a.json"] }),
    ));
    assert!(next()["msg"]["result"]["subscription"].is_string());

    std::fs::write(s.0.join("main/a.md"), "changed\n").unwrap();
    let heard = next();
    assert_eq!(heard["to"], "shell");
    assert_eq!(heard["msg"]["method"], "watch.invalidated");
    assert_eq!(heard["msg"]["params"]["refs"], json!(["main:a.md"]));

    let base = format!(
        "sha256:{}",
        "ca3d163bab055381827226140568f3bef7eaac187cebd76878e0b63e9e442356"
    );
    send(request(
        "shell",
        4,
        "file.write",
        json!({ "ref": "main:apps/w/data/a.json", "content": "[]\n", "baseRevision": base }),
    ));
    let mut got = vec![next(), next()];
    got.sort_by_key(|l| l["to"] == "shell");
    assert_eq!(got[1]["msg"]["id"], 4, "the write's reply: {got:?}");
    assert_eq!(got[0]["to"], instance.as_str());
    assert_eq!(got[0]["msg"]["params"]["reason"], "self");

    drop(stdin);
    assert!(child.wait().expect("wait").success());
    reader.join().expect("reader");
}

#[test]
fn a_chosen_workspace_is_topped_up_when_the_helper_starts_and_given_sources_never_are() {
    let s = scratch();
    let hello = [request("shell", 1, "core.hello", json!({}))];
    exchange(&s, &hello);
    assert!(
        !s.0.join("main/AGENTS.md").exists(),
        "given sources are the host's"
    );

    // Sources from machine state, as the desktop app starts its helper.
    let state = s.0.join("machine");
    let default = s.0.join("default");
    let args = [
        "--state".as_ref(),
        state.as_os_str(),
        "--workspace".as_ref(),
        default.as_os_str(),
    ];
    helper(&args, &hello);
    assert!(
        !default.exists(),
        "nothing is made before a folder is chosen"
    );
    std::fs::write(
        state.join("sources.json"),
        json!({ "version": 1, "main": s.0.join("main") }).to_string(),
    )
    .unwrap();
    let replies = helper(&args, &hello);
    assert_eq!(replies[0]["msg"]["result"]["apiVersion"], 1);
    let guide = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/AGENTS.md");
    assert_eq!(
        std::fs::read(s.0.join("main/AGENTS.md")).unwrap(),
        std::fs::read(guide).unwrap(),
        "seeded before the first reply"
    );
    std::fs::remove_file(s.0.join("main/AGENTS.md")).unwrap();
    helper(&args, &hello);
    assert!(
        !s.0.join("main/AGENTS.md").exists(),
        "what the user deleted stays deleted"
    );
}

/// `spec/refs-and-storage.md` §8: the desktop's helper alone holds what
/// apps' own files have, from the first listing on, so a page a program
/// replaced on disk is put back though nobody had opened it.
#[cfg(target_os = "macos")]
#[test]
fn the_helper_gives_back_a_page_a_program_replaced_that_was_never_opened() {
    use std::time::Duration;
    let s = scratch();
    let state = s.0.join("state");
    let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["core", "--stdio", "--source"])
        .arg(format!("main={}", s.0.join("main").display()))
        .arg("--state")
        .arg(&state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn artidir core --stdio");
    let mut stdin = child.stdin.take().expect("stdin");
    let heard = common::Heard::of(child.stdout.take().expect("stdout"));
    let mut id = 0;
    let mut ask = |method: &str, params: Value| {
        id += 1;
        writeln!(stdin, "{}", request("shell", id, method, params)).expect("write");
        let line = heard.waits_for(&format!("\"id\":{id},"), Duration::from_secs(10));
        serde_json::from_str::<Value>(&line).expect("JSON")["msg"]["result"].clone()
    };
    let until = |what: &str, done: &mut dyn FnMut() -> bool| {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(std::time::Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    ask("catalog.agents", json!({}));
    until("the page is held", &mut || {
        let held = std::fs::read_dir(state.join("history/held")).expect("held");
        held.flatten()
            .any(|entry| !entry.file_name().as_encoded_bytes().starts_with(b"."))
    });
    let page = s.0.join("main/apps/w/app.html");
    let was = std::fs::read(&page).unwrap();
    std::fs::write(&page, "").unwrap();
    let target = json!({ "ref": "main:apps/w/app.html" });
    let mut entry = Value::Null;
    until("the change is recorded", &mut || {
        // The oldest: what was there before the change.
        let listed = ask("history.list", target.clone())["entries"].clone();
        entry = listed
            .as_array()
            .and_then(|e| e.last().cloned())
            .unwrap_or_default();
        !entry.is_null()
    });
    assert_eq!(entry["op"], "seen");
    let empty = "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    ask(
        "history.restore",
        json!({ "ref": target["ref"], "revision": entry["after"], "baseRevision": empty }),
    );
    assert_eq!(std::fs::read(&page).unwrap(), was);

    drop(stdin);
    assert!(child.wait().expect("wait").success());
}
