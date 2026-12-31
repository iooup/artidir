//! What the `artidir` command's integration tests share: the repository,
//! the binary's output as text, and scratch folders it runs in, with the
//! tree a command that only reads must leave as it was.

// Test code: a failed expectation is the failure. Each test file uses part
// of this module.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

/// The programs this process's tests start, and the sockets they make,
/// one kind at a time. On macOS a socket is made, then marked
/// close-on-exec, so a program another test starts in between inherits
/// it: a listening socket that a `serve` or a listener inherits holds its
/// port for as long as that program runs, and the test that wanted the
/// port waits on it; a connection one inherits stays open.
static STARTING: RwLock<()> = RwLock::new(());

/// Starts a program with no socket of this process half made.
pub fn starting<T>(start: impl FnOnce() -> T) -> T {
    let _alone = STARTING.write().unwrap_or_else(PoisonError::into_inner);
    start()
}

/// Makes a socket while no program of this process starts.
pub fn socket<T>(make: impl FnOnce() -> T) -> T {
    let _among = STARTING.read().unwrap_or_else(PoisonError::into_inner);
    make()
}

/// The repository's root.
pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

/// What the binary wrote, as text.
pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `artidir` with `args` in the repository's root.
pub fn artidir_in_repo(args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_artidir"));
    command
        .args(args)
        .current_dir(repo())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    starting(|| command.spawn())
        .unwrap()
        .wait_with_output()
        .unwrap()
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A scratch folder, removed when dropped. Where `artidir` runs in it, the
/// workspace is `ws` and machine state `state`.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// An empty scratch folder, named for what uses it.
    pub fn empty(what: &str) -> Scratch {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("artidir-{what}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    /// A workspace with one app, `apps/w`, whose `data/board.json` its
    /// schema holds to an object with `n`, and a note, `notes.md`.
    pub fn workspace() -> Scratch {
        let s = Scratch::empty("cli");
        s.file("ws/apps/w/app.html", "<!doctype html><p>w</p>");
        s.file(
            "ws/apps/w/arti.json",
            r#"{ "arti": 2, "schemas": { "board.json": "schemas/board.json" } }"#,
        );
        s.file(
            "ws/apps/w/schemas/board.json",
            r#"{ "type": "object", "required": ["n"] }"#,
        );
        s.file("ws/apps/w/data/board.json", "{ \"n\": 0 }\n");
        s.file("ws/notes.md", "a note\n");
        s
    }

    /// Writes `text` at `rel`, making the folders above it.
    pub fn file(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Every path below the scratch folder, never through a symlink, with
    /// whether it is a folder, its size, and its modification time: what a
    /// command that only reads must leave as it was.
    pub fn tree(&self) -> BTreeMap<String, (bool, u64, Option<SystemTime>)> {
        fn walk(
            root: &Path,
            dir: &Path,
            out: &mut BTreeMap<String, (bool, u64, Option<SystemTime>)>,
        ) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries {
                let path = entry.unwrap().path();
                let meta = std::fs::symlink_metadata(&path).unwrap();
                let rel = path.strip_prefix(root).unwrap().to_string_lossy();
                out.insert(
                    rel.into_owned(),
                    (meta.is_dir(), meta.len(), meta.modified().ok()),
                );
                if meta.is_dir() {
                    walk(root, &path, out);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.0, &self.0, &mut out);
        out
    }

    /// `artidir` with `args` in the workspace, `stdin` its input.
    pub fn artidir(&self, args: &[&str], stdin: &str) -> Output {
        self.artidir_with(args, stdin, &[])
    }

    /// `artidir` with `vars` set in its environment; a writer's name or run
    /// the caller's own environment holds never reaches it.
    pub fn artidir_with(&self, args: &[&str], stdin: &str, vars: &[(&str, &str)]) -> Output {
        std::fs::create_dir_all(self.0.join("ws")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_artidir"));
        command
            .args(args)
            .current_dir(self.0.join("ws"))
            .env("ARTIDIR_STATE_DIR", self.0.join("state"))
            .env("ARTIDIR_WORKSPACE", self.0.join("ws"))
            .env_remove("ARTIDIR_BY")
            .env_remove("ARTIDIR_RUN")
            .envs(vars.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = starting(|| command.spawn()).unwrap();
        // A command that refuses its arguments can end before it reads.
        let given = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        if let Err(error) = given {
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{error}");
        }
        child.wait_with_output().unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `artidir serve`, started by a shell that ends it when the shell's own
/// input closes. The test holds that input, so `serve` ends however the
/// test ends, killed among them; the shell's status is then `serve`'s.
pub struct Served {
    shell: Child,
    /// `serve`'s process id.
    pub pid: u32,
    input: Option<ChildStdin>,
    /// What `serve`, and the listener it starts, say.
    pub stderr: Option<ChildStderr>,
}

/// Starts `serve` in the background, says its id, then waits for its own
/// input to close and ends it. A background job's input is `/dev/null`.
const SERVED: &str = "\"$0\" serve & child=$!; echo \"$child\"; read -r line; kill \"$child\" 2>/dev/null; wait \"$child\"";

impl Served {
    /// `serve` in `dir`, with `vars` in its environment.
    pub fn start(dir: &Path, vars: &[(&str, PathBuf)]) -> Served {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(SERVED)
            .arg(env!("CARGO_BIN_EXE_artidir"))
            .current_dir(dir)
            .envs(vars.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut shell = starting(|| command.spawn()).unwrap();
        let stdout = shell.stdout.take().unwrap();
        // Guarded before its id is read: a shell that never says it is
        // ended however the test ends.
        let mut served = Served {
            pid: 0,
            input: shell.stdin.take(),
            stderr: shell.stderr.take(),
            shell,
        };
        let said = Heard::of(stdout).waits_for("", FINISHING);
        served.pid = said.trim().parse().unwrap();
        served
    }

    /// Waits for `serve` to end by itself, then ends its shell: `serve`'s
    /// status, never one the shell's signal gave it. One still running
    /// after `FINISHING` fails the test.
    pub fn exits(&mut self) -> ExitStatus {
        let deadline = Instant::now() + FINISHING;
        while alive(self.pid) {
            assert!(
                Instant::now() < deadline,
                "serve still runs after {FINISHING:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        self.end()
    }

    /// Ends `serve`, if it still runs, and its shell: `serve`'s status as
    /// the shell gives it.
    pub fn end(&mut self) -> ExitStatus {
        drop(self.input.take());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if let Some(status) = self.shell.try_wait().unwrap() {
                return status;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // Never `kill 0`, which names the whole process group.
        if self.pid != 0 {
            let _ = starting(|| {
                Command::new("kill")
                    .args(["-KILL", &self.pid.to_string()])
                    .status()
            });
        }
        let _ = self.shell.kill();
        self.shell.wait().unwrap()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.end();
    }
}

/// Whether the process `pid` runs: `ps` names its state, and it is not a
/// zombie, which has ended and waits for its parent to reap it, and which
/// a signal of `kill -0` still reaches.
pub fn alive(pid: u32) -> bool {
    let out = finished(Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]));
    let state = text(&out.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

/// How long a command a test runs to its end may take, and a line a
/// process says at once may take to come.
pub const FINISHING: Duration = Duration::from_secs(60);

/// A child process, killed and reaped however the test ends.
pub struct Guarded(pub Child);

impl Drop for Guarded {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

/// Runs `command` to its end with no input, and gives what it printed.
/// One that has not ended within `FINISHING` is killed, and fails the
/// test.
pub fn finished(command: &mut Command) -> Output {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = Guarded(starting(|| command.spawn()).unwrap());
    let all = |mut stream: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stream.read_to_end(&mut bytes);
            bytes
        })
    };
    let stdout = all(Box::new(child.0.stdout.take().unwrap()));
    let stderr = all(Box::new(child.0.stderr.take().unwrap()));
    let deadline = Instant::now() + FINISHING;
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "{command:?} still runs after {FINISHING:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    Output {
        status,
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

/// What a process says on one of its streams, line by line, read by a
/// thread of its own to the stream's end, so the stream never fills and
/// each wait for a line has a deadline.
pub struct Heard {
    lines: mpsc::Receiver<String>,
    said: Arc<Mutex<Vec<String>>>,
}

impl Heard {
    pub fn of(stream: impl Read + Send + 'static) -> Heard {
        let (tx, lines) = mpsc::channel();
        let said = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&said);
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                kept.lock().unwrap().push(line.clone());
                let _ = tx.send(line);
            }
        });
        Heard { lines, said }
    }

    /// The next line that holds `text`, passing over the others; none
    /// within `patience` fails the test.
    pub fn waits_for(&self, text: &str, patience: Duration) -> String {
        let deadline = Instant::now() + patience;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) if line.contains(text) => return line,
                Ok(_) => {}
                Err(_) => panic!(
                    "no line with {text:?} within {patience:?}; it said {:?}",
                    self.said()
                ),
            }
        }
    }

    /// Everything it said so far.
    pub fn said(&self) -> String {
        self.said.lock().unwrap().join("\n")
    }
}
