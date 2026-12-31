//! `artidir serve` (decision 54, `spec/cli.md` §1): the device listener as
//! a host of its own, driven through the binary with scratch machine state
//! and a scratch workspace, on loopback ports the test picks. Every
//! process a test starts ends however the test ends: serve ends when the
//! input the test holds closes, and the listener it started ends with
//! its own input.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use artidir_core::rpc::secret_digest;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod common;

use common::{Heard, Scratch, Served, alive, finished, socket, text};

/// A test secret, never a real one.
const SECRET: &str = "5e5e00005e5e00005e5e00005e5e00005e5e00005e5e00005e5e00005e5e0000";

/// How long a test waits for what must come.
const PATIENCE: Duration = Duration::from_secs(20);

/// A free loopback port: one the system picks, given back at once.
fn free_port() -> u16 {
    socket(|| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A workspace with a note, and machine state with no record yet.
fn scratch() -> Scratch {
    let s = Scratch::empty("serve");
    s.file("ws/notes/hello.md", "hello\n");
    std::fs::create_dir_all(s.0.join("state")).unwrap();
    std::fs::create_dir_all(s.0.join("home")).unwrap();
    s
}

/// Writes `devices.json` as the core does, by a rename, so serve never
/// reads it half written: the listener `on` at `port`, with the test
/// device when `device`.
fn record(s: &Scratch, on: bool, port: Option<u16>, device: bool) {
    let mut file = json!({"version": 1, "on": on, "devices": []});
    if let Some(port) = port {
        file["port"] = json!(port);
    }
    if device {
        file["devices"] = json!([
            {"id": "d-0000000000005e5e", "name": "Test phone", "secret": secret_digest(SECRET)}
        ]);
    }
    let staged = s.0.join("state/.devices.json.staged");
    std::fs::write(&staged, file.to_string()).unwrap();
    std::fs::rename(&staged, s.0.join("state/devices.json")).unwrap();
}

/// `artidir serve` over the scratch, with what it says on standard error.
struct Serve {
    served: Served,
    heard: Heard,
}

impl Serve {
    fn start(s: &Scratch) -> Serve {
        let mut served = Served::start(
            &s.0,
            &[
                ("HOME", s.0.join("home")),
                ("ARTIDIR_STATE_DIR", s.0.join("state")),
                ("ARTIDIR_WORKSPACE", s.0.join("ws")),
            ],
        );
        let heard = Heard::of(served.stderr.take().unwrap());
        Serve { served, heard }
    }

    /// The next line that holds `text`, passing over the others.
    fn waits_for(&self, text: &str) -> String {
        self.heard.waits_for(text, PATIENCE)
    }

    /// Everything it said so far.
    fn said(&self) -> String {
        self.heard.said()
    }
}

/// One connection, as a device holds it.
struct Device {
    stream: TcpStream,
    lines: BufReader<TcpStream>,
}

impl Device {
    fn hello(port: u16) -> Device {
        let stream = socket(|| TcpStream::connect((Ipv4Addr::LOCALHOST, port))).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let lines = BufReader::new(stream.try_clone().unwrap());
        let mut device = Device { stream, lines };
        writeln!(device.stream, "{}", json!({"secret": SECRET})).unwrap();
        device
    }

    /// The device's `core.hello`.
    fn greets(&mut self) -> Value {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "core.hello", "params": {}});
        writeln!(self.stream, "{}", json!({"as": "device", "msg": msg})).unwrap();
        loop {
            let mut line = String::new();
            assert!(self.lines.read_line(&mut line).unwrap() > 0, "a reply");
            let line: Value = serde_json::from_str(&line).unwrap();
            if line["msg"]["id"] == 1 {
                return line["msg"].clone();
            }
        }
    }

    /// Whether the connection ends, the device sending nothing, before the
    /// patience runs out.
    fn ends(&mut self) -> bool {
        let mut line = String::new();
        loop {
            line.clear();
            match self.lines.read_line(&mut line) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(error) => {
                    return !matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    );
                }
            }
        }
    }
}

/// What stands in for the desktop app's listener: a listener on loopback
/// that takes each connection, counts it, and ends it, as the app's ends
/// one that sends no hello. Dropped, it is gone and the port is free.
struct App {
    taken: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl App {
    fn on(listener: TcpListener) -> App {
        listener.set_nonblocking(true).unwrap();
        let (taken, stop) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (counting, stopping) = (Arc::clone(&taken), Arc::clone(&stop));
        let thread = std::thread::spawn(move || {
            while !stopping.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok(_) => {
                        counting.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        App {
            taken,
            stop,
            thread: Some(thread),
        }
    }

    /// The connections it took.
    fn taken(&self) -> usize {
        self.taken.load(Ordering::SeqCst)
    }

    /// Waits until it has taken more than `than` connections.
    fn takes_more_than(&self, than: usize) -> bool {
        let deadline = Instant::now() + PATIENCE;
        while self.taken() <= than && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.taken() > than
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The port bound on loopback, tried until `within` runs out: a port a
/// killed listener held may take a moment to be given back, and one a
/// socket elsewhere holds for an instant is let pass.
fn takes(port: u16, within: Duration) -> Option<TcpListener> {
    let deadline = Instant::now() + within;
    loop {
        match socket(|| TcpListener::bind((Ipv4Addr::LOCALHOST, port))) {
            Ok(listener) => return Some(listener),
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => return None,
        }
    }
}

/// Kills the listener serve started, its one child.
fn ends_listener(serve: u32) {
    let deadline = Instant::now() + PATIENCE;
    let listener = loop {
        let out = finished(Command::new("pgrep").args(["-P", &serve.to_string()]));
        let pids = String::from_utf8(out.stdout).unwrap();
        if let Some(pid) = pids.split_whitespace().next() {
            break pid.to_owned();
        }
        assert!(Instant::now() < deadline, "serve runs no listener");
        std::thread::sleep(Duration::from_millis(50));
    };
    let killed = finished(Command::new("kill").args(["-KILL", &listener]));
    assert!(killed.status.success());
}

/// Whether anything accepts a connection on `port`.
fn accepts(port: u16) -> bool {
    socket(|| TcpStream::connect((Ipv4Addr::LOCALHOST, port))).is_ok()
}

/// Waits until nothing listens on `port`, so a test may bind it.
fn freed(port: u16) -> bool {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if socket(|| TcpListener::bind((Ipv4Addr::LOCALHOST, port))).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// The record changed while a device's connection idles: the device
/// removed, the port changed, the listener off and on again. Each change
/// ends the connection, and the listener comes back as the record says.
#[test]
fn serve_follows_the_record_and_each_change_ends_an_idle_connection() {
    let s = scratch();
    let first = free_port();
    record(&s, true, Some(first), true);
    let serve = Serve::start(&s);
    serve.waits_for(&format!("listening on 127.0.0.1:{first}"));
    let mut phone = Device::hello(first);
    let hello = phone.greets();
    assert_eq!(hello["result"]["device"]["name"], "Test phone", "{hello}");

    // The device removed: its idle connection ends, and the listener is
    // back at the same port, where the device is no longer known.
    record(&s, true, Some(first), false);
    assert!(phone.ends(), "the removed device's connection ends");
    serve.waits_for("devices.json changed");
    serve.waits_for(&format!("listening on 127.0.0.1:{first}"));
    let mut stranger = Device::hello(first);
    assert!(
        stranger.ends(),
        "refused: {}",
        "a device no longer in the record"
    );

    // Back, then the port changed: the listener moves.
    record(&s, true, Some(first), true);
    serve.waits_for(&format!("listening on 127.0.0.1:{first}"));
    let mut phone = Device::hello(first);
    assert!(phone.greets()["result"].is_object());
    let second = free_port();
    record(&s, true, Some(second), true);
    assert!(phone.ends(), "the connection at the old port ends");
    serve.waits_for(&format!("listening on 127.0.0.1:{second}"));
    assert!(freed(first), "nothing listens at the old port");
    let mut phone = Device::hello(second);
    assert!(phone.greets()["result"].is_object());

    // Off: the connection ends and nothing listens; on: back.
    record(&s, false, Some(second), true);
    assert!(phone.ends(), "off ends the connection");
    serve.waits_for("the listener is off");
    assert!(freed(second), "nothing listens while off");
    record(&s, true, Some(second), true);
    serve.waits_for(&format!("listening on 127.0.0.1:{second}"));
    let mut phone = Device::hello(second);
    assert!(phone.greets()["result"].is_object());

    // A change to reach alone ends nothing.
    let mut file: Value =
        serde_json::from_str(&std::fs::read_to_string(s.0.join("state/devices.json")).unwrap())
            .unwrap();
    file["reach"] = json!({"host": "phone-bridge.example"});
    std::fs::write(s.0.join("state/.staged"), file.to_string()).unwrap();
    std::fs::rename(s.0.join("state/.staged"), s.0.join("state/devices.json")).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert!(phone.greets()["result"].is_object(), "still connected");

    let said = serve.said();
    assert!(!said.contains(SECRET), "{said}");
    assert!(!said.contains(&secret_digest(SECRET)), "{said}");
    assert!(!said.contains("Test phone"), "names no device: {said}");
}

/// A port another program holds — the desktop app's listener, which
/// `App` stands in for — is waited for, and serve looks at it only by
/// connecting: the app takes a connection a second. The app restarting
/// its listener is `App` gone and back within serve's three seconds: in
/// between, each bind the test tries succeeds, so serve held the port at
/// none of them, and the app binds it again. Free for good, serve takes
/// it three seconds on. A record with no port, or off, serves nothing and
/// says so.
#[test]
fn serve_waits_for_a_held_port_and_says_why_it_serves_nothing() {
    let s = scratch();
    let serve = Serve::start(&s);
    serve.waits_for("the listener is off");
    let listener = socket(|| TcpListener::bind((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = App::on(listener);
    record(&s, true, None, true);
    serve.waits_for("names no port");
    record(&s, true, Some(port), true);
    serve.waits_for(&format!("port {port} is held by another program"));
    assert!(
        app.takes_more_than(1),
        "serve looks by connecting: {}",
        serve.said()
    );

    // The app restarts its listener: gone for a second, then back, within
    // the three seconds serve waits for. A bind every tenth of a second in
    // between must succeed within 50 ms, so serve started no listener
    // there; a bind of an instant, serve's or anything's, none of them can
    // tell. They are spaced: on macOS a socket is made close-on-exec only
    // after it is made, so one can leak into a process another test starts
    // in that instant, and a tight loop of binds meets it.
    drop(app);
    let gone = Instant::now();
    while gone.elapsed() < Duration::from_secs(1) {
        let bound = takes(port, Duration::from_millis(50));
        assert!(
            bound.is_some(),
            "the port is held {:?} after the app's listener went: {}",
            gone.elapsed(),
            serve.said()
        );
        drop(bound);
        std::thread::sleep(Duration::from_millis(100));
    }
    let app = App::on(takes(port, Duration::from_millis(50)).expect("the app's listener is back"));
    std::thread::sleep(Duration::from_millis(4500));
    // A listener serve started beside the app would fail its bind and say
    // so, and serve would wait again: neither line may be there.
    let said = serve.said();
    assert!(!said.contains("listening on"), "{said}");
    assert!(!said.contains("cannot listen"), "{said}");
    assert!(app.takes_more_than(1), "serve still looks, by connecting");

    // The app quits: three seconds on, serve takes the port.
    drop(app);
    let quit = Instant::now();
    serve.waits_for(&format!("listening on 127.0.0.1:{port}"));
    assert!(
        quit.elapsed() >= Duration::from_millis(2900),
        "serve took the port {:?} after the app quit",
        quit.elapsed()
    );
    let mut phone = Device::hello(port);
    assert!(phone.greets()["result"].is_object());
}

/// A listener of serve's that ends, its port then taken by another
/// program within the looks that follow — free at the first, as a port is
/// while the desktop app restarts its listener — is waited for again, as a
/// held port is. One that ends with the port left free through them all
/// ends serve with exit 3.
#[test]
fn a_listener_that_ends_waits_for_a_port_another_program_took() {
    let s = scratch();
    let port = free_port();
    record(&s, true, Some(port), true);
    let mut serve = Serve::start(&s);
    serve.waits_for(&format!("listening on 127.0.0.1:{port}"));

    // Ended, and its port taken by another program a moment later: serve
    // waits.
    ends_listener(serve.served.pid);
    let held = takes(port, PATIENCE).expect("the port, once the listener ended");
    serve.waits_for(&format!("port {port} is held by another program"));
    std::thread::sleep(Duration::from_millis(4500));
    assert!(alive(serve.served.pid), "serve waits: {}", serve.said());
    drop(held);
    serve.waits_for(&format!("listening on 127.0.0.1:{port}"));
    let mut phone = Device::hello(port);
    assert!(phone.greets()["result"].is_object());

    // Ended, and its port left free: serve ends.
    ends_listener(serve.served.pid);
    serve.waits_for("ended on its own");
    let status = serve.served.exits();
    assert_eq!(status.code(), Some(3), "{status:?}: {}", serve.said());
}

/// A record that cannot be read reads as off: nothing is served until it
/// is written again.
#[test]
fn a_record_that_cannot_be_read_serves_nothing() {
    let s = scratch();
    let port = free_port();
    record(&s, true, Some(port), true);
    let serve = Serve::start(&s);
    serve.waits_for(&format!("listening on 127.0.0.1:{port}"));
    let mut phone = Device::hello(port);
    assert!(phone.greets()["result"].is_object());
    std::fs::write(s.0.join("state/.staged"), "{ broken").unwrap();
    std::fs::rename(s.0.join("state/.staged"), s.0.join("state/devices.json")).unwrap();
    assert!(phone.ends(), "the connection ends");
    serve.waits_for("the listener is off");
    assert!(freed(port), "nothing listens");
    record(&s, true, Some(port), true);
    serve.waits_for(&format!("listening on 127.0.0.1:{port}"));
}

/// A signal stops serve, and the listener it started ends with it: the
/// port is free again.
#[test]
fn a_signal_stops_serve_and_its_listener() {
    let s = scratch();
    let port = free_port();
    record(&s, true, Some(port), true);
    let mut serve = Serve::start(&s);
    serve.waits_for(&format!("listening on 127.0.0.1:{port}"));
    let mut phone = Device::hello(port);
    assert!(phone.greets()["result"].is_object());
    let killed = finished(Command::new("kill").args(["-TERM", &serve.served.pid.to_string()]));
    assert!(killed.status.success());
    assert!(phone.ends(), "the connection ends");
    assert!(freed(port), "the listener ended with it");
    assert!(!accepts(port));
    // The shell that started serve gives its status: ended by the signal.
    let status = serve.served.end();
    assert_eq!(status.code(), Some(128 + 15), "{status:?}");
}

/// Machine state that cannot be opened is refused as every command
/// refuses it, before anything listens.
#[test]
fn serve_refuses_machine_state_it_cannot_open() {
    let s = scratch();
    s.file("not-a-folder", "x");
    let out = finished(
        Command::new(env!("CARGO_BIN_EXE_artidir"))
            .arg("serve")
            .current_dir(&s.0)
            .env("HOME", s.0.join("home"))
            .env("ARTIDIR_STATE_DIR", s.0.join("not-a-folder"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws")),
    );
    let said = text(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{said}");
    assert!(said.starts_with("artidir serve: "), "{said}");
    assert!(!said.contains("listening"), "{said}");
}
