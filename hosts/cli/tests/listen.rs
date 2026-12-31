//! The device listener, `artidir core --listen` (decision 40,
//! `spec/api.md` §1), driven through the binary over a loopback socket,
//! with scratch sources and machine state.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use artidir_core::rpc::{Config, Ctx, Dispatcher, Principal, SourceConfig, secret_digest};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod common;

use common::{Scratch, finished, repo, socket, starting, text};

/// A test secret, never a real one.
const SECRET: &str = "d00d0000d00d0000d00d0000d00d0000d00d0000d00d0000d00d0000d00d0000";

/// How long a test waits for what must come.
const PATIENCE: Duration = Duration::from_secs(15);

/// A workspace, `main`, with one app and its data, and a note; with
/// `devices`, one device and the listener on.
fn scratch(devices: bool) -> Scratch {
    let s = Scratch::empty("listen");
    s.file("main/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file("main/apps/w/data/state.json", "{ \"n\": 0 }\n");
    s.file("main/notes/hello.md", "hello\n");
    if devices {
        let file = json!({"version": 1, "on": true, "devices": [
            {"id": "d-000000000000d00d", "name": "Test device", "secret": secret_digest(SECRET)}
        ]});
        s.file("state/devices.json", &file.to_string());
    } else {
        std::fs::create_dir_all(s.0.join("state")).unwrap();
    }
    s
}

/// The listener over a scratch workspace, on a free loopback port.
struct Listener {
    child: Child,
    address: SocketAddr,
}

impl Listener {
    fn start(s: &Scratch) -> Listener {
        Listener::spawn(s, &[], true)
    }

    /// The listener; with `keep_reading` false, the reader of its standard
    /// error is gone once it said where it listens, as when the app that
    /// started it was killed.
    fn start_reading_errors(s: &Scratch, keep_reading: bool) -> Listener {
        Listener::spawn(s, &[], keep_reading)
    }

    /// The listener over `main` and each of `mounted`, a folder of the
    /// scratch that is a source under its own name.
    fn start_with(s: &Scratch, mounted: &[&str]) -> Listener {
        Listener::spawn(s, mounted, true)
    }

    fn spawn(s: &Scratch, mounted: &[&str], keep_reading: bool) -> Listener {
        let mut command = Command::new(env!("CARGO_BIN_EXE_artidir"));
        command
            .args(["core", "--listen", "127.0.0.1:0", "--source"])
            .arg(format!("main={}", s.0.join("main").display()));
        for id in mounted {
            command
                .arg("--source")
                .arg(format!("{id}={}", s.0.join(id).display()));
        }
        command
            .arg("--state")
            .arg(s.0.join("state"))
            // Held open: the listener ends when its input closes.
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = starting(|| command.spawn()).unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        // Guarded before it says where it listens: one that never says is
        // ended however the test ends.
        let mut listener = Listener {
            child,
            address: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        };
        let (said, line) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = stderr.read_line(&mut line);
            let _ = said.send(line);
            if keep_reading {
                // The rest of standard error is drained, never kept.
                let mut rest = String::new();
                while stderr.read_line(&mut rest).is_ok_and(|n| n > 0) {
                    rest.clear();
                }
            }
        });
        let line = line
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| panic!("no address it listens on within {PATIENCE:?}"));
        listener.address = line
            .trim()
            .strip_prefix("artidir core: listening on ")
            .unwrap_or_else(|| panic!("the address it listens on, not {line:?}"))
            .parse()
            .unwrap();
        listener
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One connection, as a device holds it.
struct Device {
    stream: TcpStream,
    lines: BufReader<TcpStream>,
}

impl Device {
    fn hello(address: SocketAddr, secret: &str) -> Device {
        let mut stream = socket(|| TcpStream::connect(address)).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let lines = BufReader::new(stream.try_clone().unwrap());
        writeln!(stream, "{}", json!({"secret": secret})).unwrap();
        Device { stream, lines }
    }

    fn send(&mut self, who: &str, id: u64, method: &str, params: Value) {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stream, "{}", json!({"as": who, "msg": msg})).unwrap();
    }

    /// The next line; none once the listener ended the connection. A wait
    /// past `PATIENCE`, which is neither a line nor the end, fails the
    /// test.
    fn next(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(0) => None,
            Ok(_) => Some(serde_json::from_str(&line).unwrap()),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                panic!("neither a line nor the end within {PATIENCE:?}")
            }
            Err(_) => None,
        }
    }

    /// Whether the connection ended: the end read, or a reset; a wait that
    /// runs out is not an end.
    fn ended(&mut self) -> bool {
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => !matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
        }
    }

    /// The reply addressed `to` with `id`; notifications on the way are
    /// passed over.
    fn call(&mut self, who: &str, id: u64, method: &str, params: Value) -> Value {
        self.send(who, id, method, params);
        loop {
            let line = self.next().expect("a reply");
            if line["to"] == who && line["msg"]["id"] == id {
                return line["msg"].clone();
            }
        }
    }
}

fn reason(msg: &Value) -> &str {
    msg["error"]["data"]["reason"].as_str().unwrap_or("")
}

#[test]
fn listen_takes_a_loopback_literal_and_nothing_else() {
    for bad in [
        "0.0.0.0:0",
        "localhost:7790",
        "192.168.1.20:0",
        "[::]:0",
        "7790",
    ] {
        let s = scratch(false);
        let out = finished(
            Command::new(env!("CARGO_BIN_EXE_artidir"))
                .args(["core", "--listen", bad, "--source"])
                .arg(format!("main={}", s.0.join("main").display()))
                .arg("--state")
                .arg(s.0.join("state")),
        );
        assert_eq!(out.status.code(), Some(2), "{bad}: {}", text(&out.stderr));
    }
    let both = finished(Command::new(env!("CARGO_BIN_EXE_artidir")).args([
        "core",
        "--stdio",
        "--listen",
        "127.0.0.1:0",
    ]));
    assert_eq!(both.status.code(), Some(2), "{}", text(&both.stderr));
}

#[test]
fn without_devices_json_the_listener_serves_no_one() {
    let s = scratch(false);
    let listener = Listener::start(&s);
    let mut device = Device::hello(listener.address, SECRET);
    let line = device.next().expect("one refusal");
    assert_eq!(line["to"], "device");
    assert_eq!(reason(&line["msg"]), "forbidden", "{line}");
    assert_eq!(device.next(), None, "then the connection closes");
}

/// Every method of the API whose principals do not name `device` is
/// refused over the socket, and so are the shell and guests' own.
#[test]
fn a_device_is_refused_every_method_that_does_not_name_it() {
    let schema: Value = serde_json::from_str(
        &std::fs::read_to_string(repo().join("spec/schemas/api.v1.json")).unwrap(),
    )
    .unwrap();
    let methods = schema["methods"].as_object().unwrap();
    let s = scratch(true);
    let listener = Listener::start(&s);
    let mut device = Device::hello(listener.address, SECRET);
    let mut refused = 0;
    for (id, (name, method)) in (1..).zip(methods) {
        let principals = method["principals"].as_array().unwrap();
        if principals.contains(&json!("device")) {
            continue;
        }
        let answer = device.call("device", id, name, json!({}));
        assert_eq!(reason(&answer), "forbidden", "{name}: {answer}");
        refused += 1;
    }
    assert!(refused >= 20, "{refused} methods refused");
    let before = s.tree();
    for (id, (method, params)) in (1000..).zip([
        ("file.write", json!({"ref": "main:notes/hello.md", "content": "x", "baseRevision": "sha256:0000000000000000000000000000000000000000000000000000000000000000"})),
        ("file.create", json!({"ref": "main:notes/new.md", "content": "x"})),
    ]) {
        let answer = device.call("device", id, method, params);
        assert_eq!(reason(&answer), "forbidden", "{method}: {answer}");
    }
    let after = s.tree();
    let changed: Vec<&String> = after
        .keys()
        .filter(|path| path.starts_with("main/") && after.get(*path) != before.get(*path))
        .collect();
    assert!(
        changed.is_empty(),
        "the workspace is as it was: {changed:?}"
    );
}

/// The sequence the trial of 2026-12-05 ran with the shell's principal,
/// now as a device that only reads: hello, the apps, a guest, its data,
/// a change on the Mac, and its save refused.
#[test]
fn the_trial_s_sequence_as_a_device_that_reads() {
    let s = scratch(true);
    let listener = Listener::start(&s);
    let mut device = Device::hello(listener.address, SECRET);
    let hello = device.call("device", 1, "core.hello", json!({}));
    assert_eq!(hello["result"]["device"]["name"], "Test device", "{hello}");
    let apps = device.call("device", 2, "catalog.apps", json!({}));
    assert!(
        apps.to_string().contains("\"main:apps/w\""),
        "the app is listed: {apps}"
    );
    let opened = device.call("device", 3, "guest.open", json!({"ref": "main:apps/w"}));
    assert_eq!(
        opened["result"]["contract"]["data"]["writable"], false,
        "{opened}"
    );
    let guest = opened["result"]["instance"].as_str().unwrap().to_owned();
    let read = device.call(
        &guest,
        4,
        "file.read",
        json!({"ref": "main:apps/w/data/state.json"}),
    );
    assert_eq!(read["result"]["content"], "{ \"n\": 0 }\n", "{read}");
    let listed = device.call(
        &guest,
        5,
        "catalog.list",
        json!({"ref": "main:apps/w/data"}),
    );
    assert!(listed["result"]["entries"].is_array(), "{listed}");
    let watched = device.call(
        &guest,
        6,
        "watch.subscribe",
        json!({"refs": ["main:apps/w/data/state.json"]}),
    );
    let subscription = watched["result"]["subscription"].clone();
    assert!(subscription.is_string(), "{watched}");
    s.file("main/apps/w/data/state.json", "{ \"n\": 1 }\n");
    let start = Instant::now();
    loop {
        let line = device.next().expect("the change reaches the guest");
        if line["msg"]["method"] == "watch.invalidated" {
            assert_eq!(line["to"], guest.as_str(), "{line}");
            assert_eq!(line["msg"]["params"]["subscription"], subscription);
            break;
        }
        assert!(start.elapsed() < PATIENCE, "within {PATIENCE:?}");
    }
    let reread = device.call(
        &guest,
        7,
        "file.read",
        json!({"ref": "main:apps/w/data/state.json"}),
    );
    let saved = device.call(
        &guest,
        8,
        "file.write",
        json!({"ref": "main:apps/w/data/state.json", "content": "{ \"n\": 2 }\n",
            "baseRevision": reread["result"]["revision"]}),
    );
    assert_eq!(reason(&saved), "forbidden", "{saved}");
    let outside = device.call(
        &guest,
        9,
        "file.read",
        json!({"ref": "main:notes/hello.md"}),
    );
    assert_eq!(reason(&outside), "forbidden", "{outside}");
    device.call("device", 10, "guest.close", json!({"instance": guest}));
    let closed = {
        device.send(
            &guest,
            11,
            "file.read",
            json!({"ref": "main:apps/w/app.html"}),
        );
        device.next().expect("a refusal")
    };
    assert_eq!(closed["to"], "device", "{closed}");
    assert_eq!(reason(&closed["msg"]), "forbidden", "{closed}");
    assert_eq!(
        std::fs::read_to_string(s.0.join("main/apps/w/data/state.json")).unwrap(),
        "{ \"n\": 1 }\n"
    );
}

/// A device reads, over the socket, a mounted folder the user gave it and
/// writes nothing there; when the user takes the folder back its record
/// changes, so its connection is cut without an answer, and it connects
/// again without the folder (decision 40).
#[test]
fn a_device_reads_a_folder_it_was_given_until_the_user_takes_it_back() {
    let s = scratch(true);
    s.file("far/c.md", "c\n");
    s.file("kept/k.md", "k\n");
    let record = |sources: Value| {
        json!({"version": 1, "on": true, "devices": [
            {"id": "d-000000000000d00d", "name": "Test device",
             "secret": secret_digest(SECRET), "sources": sources}
        ]})
        .to_string()
    };
    s.file("state/devices.json", &record(json!(["far"])));
    let listener = Listener::start_with(&s, &["far", "kept"]);
    let mut device = Device::hello(listener.address, SECRET);
    let listed = device.call("device", 1, "source.list", json!({}));
    let ids: Vec<&str> = listed["result"]["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert_eq!(ids, ["main", "far"], "{listed}");
    let read = device.call("device", 2, "file.read", json!({"ref": "far:c.md"}));
    assert_eq!(read["result"]["content"], "c\n", "{read}");
    let other = device.call("device", 3, "file.read", json!({"ref": "kept:k.md"}));
    assert_eq!(reason(&other), "forbidden", "{other}");
    let made = device.call(
        "device",
        4,
        "file.create",
        json!({"ref": "far:new.md", "content": "new\n"}),
    );
    assert_eq!(reason(&made), "forbidden", "{made}");
    assert!(!s.0.join("far/new.md").exists());

    s.file("state/devices.json", &record(json!([])));
    device.send("device", 5, "file.read", json!({"ref": "far:c.md"}));
    assert_eq!(device.next(), None, "cut, and not answered");
    let mut again = Device::hello(listener.address, SECRET);
    let taken = again.call("device", 1, "file.read", json!({"ref": "far:c.md"}));
    assert_eq!(reason(&taken), "forbidden", "{taken}");
    let main = again.call(
        "device",
        2,
        "file.read",
        json!({"ref": "main:notes/hello.md"}),
    );
    assert_eq!(main["result"]["content"], "hello\n", "{main}");
}

/// An app the device opens reads the folder the user bound to it on the
/// Mac, which writes `consents.json` from a process of its own; once the
/// user takes the folder back the guest already open reads nothing there,
/// and its device stays connected (decision 40).
#[test]
fn a_folder_bound_to_an_app_is_read_on_a_device_until_the_user_takes_it_back() {
    let s = scratch(true);
    s.file(
        "main/apps/w/arti.json",
        r#"{"arti": 2, "folders": {"notes": {}}}"#,
    );
    let mac = Dispatcher::new(Config {
        sources: vec![SourceConfig {
            id: "main".into(),
            root: s.0.join("main"),
        }],
        state: Some(s.0.join("state")),
        workspace: None,
    })
    .unwrap();
    let on_the_mac = |method: &str, params: Value| {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let answer = mac.call(
            &Ctx::background(),
            &Principal::shell(),
            &request.to_string(),
        );
        let answer: Value = serde_json::from_str(answer.text().expect("an answer")).unwrap();
        assert!(answer["result"].is_object(), "{answer}");
    };
    on_the_mac(
        "consent.bind",
        json!({"ref": "main:apps/w", "name": "notes", "folder": "main:notes"}),
    );
    let listener = Listener::start(&s);
    let mut device = Device::hello(listener.address, SECRET);
    let opened = device.call("device", 1, "guest.open", json!({"ref": "main:apps/w"}));
    let guest = opened["result"]["instance"].as_str().expect("it opens");
    let read = json!({"name": "arti_read",
        "arguments": {"app": "main:apps/w", "folder": "notes", "file": "hello.md"}});
    let note = device.call(guest, 2, "tool.call", read.clone());
    assert_eq!(note["result"]["content"], "hello\n", "{note}");

    on_the_mac(
        "consent.unbind",
        json!({"ref": "main:apps/w", "name": "notes"}),
    );
    let taken = device.call(guest, 3, "tool.call", read);
    assert_eq!(reason(&taken), "forbidden", "{taken}");
    let own = device.call(
        "device",
        4,
        "file.read",
        json!({"ref": "main:notes/hello.md"}),
    );
    assert_eq!(own["result"]["content"], "hello\n", "{own}");
}

/// A device writes documents, over the socket, in a mounted folder the
/// user gave it them in, and `core.hello` names the folder; when the user
/// takes the documents back and leaves the folder to read, its record
/// changes, so its connection is cut without an answer, and it connects
/// again to read the folder and write nothing in it (decision 40).
#[test]
fn a_device_writes_documents_in_a_folder_until_the_user_takes_them_back() {
    let s = scratch(true);
    s.file("far/journal/c.md", "c\n");
    let record = |documents: Value| {
        json!({"version": 1, "on": true, "devices": [
            {"id": "d-000000000000d00d", "name": "Test device",
             "secret": secret_digest(SECRET), "sources": ["far"],
             "documentSources": documents}
        ]})
        .to_string()
    };
    s.file("state/devices.json", &record(json!(["far"])));
    let listener = Listener::start_with(&s, &["far"]);
    let mut device = Device::hello(listener.address, SECRET);
    let hello = device.call("device", 1, "core.hello", json!({}));
    assert_eq!(
        hello["result"]["device"]["documentSources"],
        json!(["far"]),
        "{hello}"
    );
    let made = device.call(
        "device",
        2,
        "file.create",
        json!({"ref": "far:journal/new.md", "content": "new\n"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
    assert_eq!(
        std::fs::read_to_string(s.0.join("far/journal/new.md")).unwrap(),
        "new\n"
    );
    let top = device.call(
        "device",
        3,
        "file.create",
        json!({"ref": "far:top.md", "content": "top\n"}),
    );
    assert_eq!(reason(&top), "forbidden", "{top}");

    s.file("state/devices.json", &record(json!([])));
    device.send(
        "device",
        4,
        "file.create",
        json!({"ref": "far:journal/late.md", "content": "late\n"}),
    );
    assert_eq!(device.next(), None, "cut, and not answered");
    assert!(!s.0.join("far/journal/late.md").exists());
    let mut again = Device::hello(listener.address, SECRET);
    let hello = again.call("device", 1, "core.hello", json!({}));
    assert!(
        hello["result"]["device"].get("documentSources").is_none(),
        "{hello}"
    );
    let taken = again.call(
        "device",
        2,
        "file.create",
        json!({"ref": "far:journal/late.md", "content": "late\n"}),
    );
    assert_eq!(reason(&taken), "forbidden", "{taken}");
    let read = again.call("device", 3, "file.read", json!({"ref": "far:journal/c.md"}));
    assert_eq!(read["result"]["content"], "c\n", "{read}");
}

/// A device removed while it holds a watch hears nothing more, though it
/// keeps sending part of a line: the change it watched is not told to it,
/// and its connection is cut, with no restart of the listener — as when
/// `artidir device remove` changes the record of a listener the desktop
/// app runs.
#[test]
fn a_removed_device_hears_nothing_more_while_it_sends_part_of_a_line() {
    let s = scratch(true);
    let mut listener = Listener::start(&s);
    let mut device = Device::hello(listener.address, SECRET);
    let watched = device.call(
        "device",
        1,
        "watch.subscribe",
        json!({"refs": ["main:notes/hello.md"]}),
    );
    assert!(watched["result"]["subscription"].is_string(), "{watched}");
    s.file(
        "state/devices.json",
        &json!({"version": 1, "on": true, "devices": []}).to_string(),
    );
    device.stream.write_all(b"{").unwrap();
    device.stream.flush().unwrap();
    s.file("main/notes/hello.md", "changed\n");
    // `next` fails the test on a wait that runs out: the loop ends only
    // when the listener ends the connection.
    while let Some(line) = device.next() {
        assert_ne!(
            line["msg"]["method"], "watch.invalidated",
            "a removed device is told of a change: {line}"
        );
    }
    assert!(device.ended(), "the connection is cut");
    assert!(
        listener.child.try_wait().unwrap().is_none(),
        "the connection was cut, and the listener still runs"
    );
}

#[test]
fn the_listener_ends_when_its_input_closes() {
    let s = scratch(true);
    let mut listener = Listener::start(&s);
    let mut device = Device::hello(listener.address, SECRET);
    let read = device.call("device", 1, "catalog.list", json!({"ref": "main:."}));
    assert!(
        read.get("result").is_some(),
        "served while its input is open: {read}"
    );
    drop(listener.child.stdin.take());
    let until = Instant::now() + PATIENCE;
    let status = loop {
        if let Some(status) = listener.child.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < until,
            "still running after its input closed"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    assert_eq!(device.next(), None, "its connection ended with it");
    assert!(
        socket(|| TcpStream::connect(listener.address)).is_err(),
        "nothing listens on its address"
    );
}

/// The app killed: its standard input closes, and so does the reader of
/// the listener's standard error. The listener still ends, though nothing
/// it writes reaches anyone.
#[test]
fn the_listener_ends_when_its_input_closes_with_no_reader_of_its_errors() {
    let s = scratch(true);
    let mut listener = Listener::start_reading_errors(&s, false);
    let mut device = Device::hello(listener.address, SECRET);
    let read = device.call("device", 1, "catalog.list", json!({"ref": "main:."}));
    assert!(read.get("result").is_some(), "served: {read}");
    drop(listener.child.stdin.take());
    let until = Instant::now() + PATIENCE;
    while listener.child.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < until,
            "still running after its input and its errors' reader closed"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(device.next(), None, "its connection ended with it");
    assert!(
        socket(|| TcpStream::connect(listener.address)).is_err(),
        "nothing listens on its address"
    );
}
