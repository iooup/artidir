//! A program stopped while it prepares a request leaves no `curl`, or a
//! `curl` with the whole request: never one that reads a configuration or
//! a body cut short, whatever it would do with it.
//!
//! Each case starts this test binary again, running only the child test
//! below, which stops itself with `SIGKILL` at one step of preparing a
//! send (`Step`). The parent then looks only at what `curl` read: the
//! stand-in's record, or what the real `curl` sent to a server of the
//! test's own on 127.0.0.1. A `curl` the program started holds a
//! descriptor of the parent's pipe, so the parent reads that pipe to its
//! end, which comes only once every process that holds it has ended: the
//! end, not a time, says what was started has ended. A process that holds
//! it past 60 seconds fails the test and is left to end by itself, as the
//! stand-in does and the real `curl` does at its own time limit; the
//! thread that reads the pipe is left with it. The child's lab is removed
//! however the test ends.

use super::lab::{KEY, Lab};
use super::loopback::read_request;
use super::{STOP, Step};
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

const CHILD: &str = "ARTIDIR_KEYS_TEST_STOP";
const AT: &str = "ARTIDIR_KEYS_TEST_STOP_AT";
const PORT: &str = "ARTIDIR_KEYS_TEST_STOP_PORT";
const PATH: &str = "/v1/items";

const STEPS: [Step; 7] = [
    Step::BodyRead,
    Step::KeyRead,
    Step::Half,
    Step::BodyWritten,
    Step::ConfigWritten,
    Step::Begun,
    Step::Started,
];

/// A body of `len` bytes, every byte value in turn.
fn body(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

/// What came of a program stopped at one step.
struct Stopped {
    /// The child's lab, where the stand-in recorded what it read.
    lab: PathBuf,
    /// The child's folder of the program's.
    folder: PathBuf,
}

impl Drop for Stopped {
    fn drop(&mut self) {
        // The child was ended before its lab could remove itself.
        let _ = std::fs::remove_dir_all(&self.lab);
    }
}

/// Runs the child, stopped at `step`, sending `body`; to the real `curl`
/// and a server on `port` when one is given.
fn stopped_at(step: Step, body: &[u8], port: Option<u16>) -> Stopped {
    let parent = Lab::new();
    std::fs::write(parent.root.join("body"), body).unwrap();
    let (mut ended, holds) = std::io::pipe().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        .args([
            "--exact",
            "tests::stop::child_stops_itself",
            "--ignored",
            "--test-threads=1",
        ])
        .env(CHILD, &parent.root)
        .env(AT, (step as u8).to_string())
        // The child's standard input is the pipe's writing end: only the
        // child is given it, and the child hands a copy to what it starts.
        .stdin(holds)
        .stdout(std::process::Stdio::null());
    if let Some(port) = port {
        child.env(PORT, port.to_string());
    }
    let status = child.status().unwrap();
    // The command holds the writing end it was given until it is dropped.
    drop(child);
    assert_eq!(
        status.signal(),
        Some(9),
        "the child was to stop itself at {step:?}, and did not: {status}"
    );
    // The child named its lab before it stopped: it is removed however
    // the test ends from here.
    let read = |name: &str| PathBuf::from(std::fs::read_to_string(parent.root.join(name)).unwrap());
    let stopped = Stopped {
        lab: read("child-lab"),
        folder: read("child-folder"),
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut rest = Vec::new();
        let _ = ended.read_to_end(&mut rest);
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(60))
        .unwrap_or_else(|_| panic!("a program the child started at {step:?} never ended"));
    // However it was stopped, no byte of a body is left under a name.
    for entry in std::fs::read_dir(&stopped.folder).into_iter().flatten() {
        let name = entry.unwrap().file_name();
        assert!(
            !name.to_string_lossy().starts_with(".body."),
            "stopped at {step:?}: {name:?} is left"
        );
    }
    stopped
}

/// The stand-in's record, by its name; `None` when it never wrote it.
fn record(lab: &Path, name: &str) -> Option<Vec<u8>> {
    std::fs::read(lab.join("rec").join(name)).ok()
}

/// Whether the stand-in read the whole request: the configuration to its
/// last line, the key's header in it, and the body to its last byte. With
/// no body, the request is a `GET`, whose last line is the key's.
fn whole(lab: &Path, body: &[u8]) -> Result<(), String> {
    let config = String::from_utf8(record(lab, "curl.config.1").unwrap_or_default())
        .map_err(|_| "a configuration that is not text".to_owned())?;
    let last = if body.is_empty() {
        format!("header = \"Authorization: Bearer {KEY}\"\n")
    } else {
        "data-binary = \"@-\"\n".to_owned()
    };
    if !config.ends_with(&last) {
        return Err(format!(
            "curl read a configuration cut short, {} bytes ending {:?}",
            config.len(),
            &config[config.len().saturating_sub(40)..]
        ));
    }
    let key = format!("header = \"Authorization: Bearer {KEY}\"\n");
    if config.matches(&key).count() != 1 {
        return Err("curl read no key's header, or more than one".to_owned());
    }
    if !config.contains(&format!("{PATH}\"\n")) {
        return Err("curl read no URL".to_owned());
    }
    let read = record(lab, "curl.body.1").unwrap_or_default();
    if read != body {
        return Err(format!(
            "curl read {} bytes of a body of {}",
            read.len(),
            body.len()
        ));
    }
    Ok(())
}

#[test]
fn a_program_stopped_while_it_prepares_leaves_no_curl_or_one_with_the_whole_request() {
    // A body larger than the child's pipes hold, one that a pipe holds,
    // and none, whose configuration is what is cut halfway.
    for len in [300_000, 100, 0] {
        let body = body(len);
        for step in STEPS {
            let stopped = stopped_at(step, &body, None);
            let started = record(&stopped.lab, "curl.calls").is_some();
            if step == Step::Started {
                assert!(
                    started,
                    "the child stopped once curl was started, and none was"
                );
                if let Err(why) = whole(&stopped.lab, &body) {
                    panic!("stopped once curl was started, with a body of {len}: {why}");
                }
            } else {
                assert!(
                    !started,
                    "stopped at {step:?}, before curl was to start, with a body of {len}: one was started"
                );
            }
        }
    }
}

/// The real `curl`, started by a program stopped at once: the server must
/// get the whole request. A request that never came, from a `curl` that
/// could not resolve or reach where it was sent, is as much a failure as
/// one cut short.
#[test]
fn the_real_curl_of_a_program_stopped_as_it_starts_sends_the_whole_request() {
    if !Path::new(crate::program::CURL).exists() {
        println!("skip: no {}", crate::program::CURL);
        return;
    }
    for len in [300_000, 100] {
        let body = body(len);
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = server.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let request = read_request(&mut stream);
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            let _ = tx.send(request);
        });
        let _stopped = stopped_at(Step::Started, &body, Some(port));
        let request = rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("curl sent nothing, with a body of {len}"));
        let end = request
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or_else(|| panic!("curl sent a request cut short in its head"));
        let head = String::from_utf8_lossy(&request[..end]);
        assert!(
            head.starts_with(&format!("POST {PATH} HTTP/1.1\r\n")),
            "{head}"
        );
        assert!(head.contains(&format!("\r\nAuthorization: Bearer {KEY}")));
        assert_eq!(request.len() - end - 4, body.len(), "the body curl sent");
        assert!(request[end + 4..] == body[..], "the body curl sent differs");
    }
}

#[test]
#[ignore = "run by the tests above, in a child process"]
fn child_stops_itself() {
    let Some(parent) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let at: u8 = std::env::var(AT).unwrap().parse().unwrap();
    // A copy of the parent's pipe that what this process starts is given,
    // as it is given every descriptor not closed when it starts.
    let copy = rustix::io::dup(std::io::stdin().as_fd()).unwrap();
    std::mem::forget(copy);
    let lab = Lab::new();
    lab.bound("mail");
    std::fs::write(
        parent.join("child-lab"),
        lab.root.to_string_lossy().as_bytes(),
    )
    .unwrap();
    std::fs::write(
        parent.join("child-folder"),
        lab.folder().to_string_lossy().as_bytes(),
    )
    .unwrap();
    let mut ctx = lab.ctx();
    if let Ok(port) = std::env::var(PORT) {
        ctx.lab.curl = None;
        ctx.lab.origin = Some(format!("http://127.0.0.1:{port}"));
    }
    let body = std::fs::read(parent.join("body")).unwrap();
    let method = if body.is_empty() { "GET" } else { "POST" };
    // Pipes of 64 KiB, as a Mac's, whatever this system's page size, so a
    // large body goes through its file.
    super::PIPE_ROOM.with(|room| room.set(Some(65_536)));
    STOP.store(at, Ordering::SeqCst);
    let ran = super::lab::run_with(&ctx, &["send", "mail", method, PATH], Cursor::new(body));
    // Reached only when the step was never come to.
    panic!(
        "the send ended with {} and never stopped: {}",
        ran.code, ran.err
    );
}
