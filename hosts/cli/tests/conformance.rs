//! Level A over the core helper channel (`spec/conformance.md` §1): the
//! same cases as the in-process run, through `artidir core --stdio`, and
//! through the device listener, `artidir core --listen`. The helper serves
//! the shell and the guests it opens; the listener a device and the guests
//! it opens, with the helper beside it, over the same sources and machine
//! state, for the shell's steps. Cases for the CLI or an MCP client are
//! served by neither; the in-process run covers them.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use artidir_conformance as runner;
use runner::Host;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long a reply may take.
const REPLY_WITHIN: Duration = Duration::from_secs(30);

/// The lines one end of a channel writes, read on a thread of their own;
/// notifications wait here per principal until taken.
struct Lines {
    lines: Receiver<Value>,
    held: HashMap<String, VecDeque<String>>,
}

impl Lines {
    fn read(from: impl Read + Send + 'static) -> Lines {
        let (sent, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(from).lines() {
                let Ok(line) = line else { return };
                let Ok(envelope) = serde_json::from_str::<Value>(&line) else {
                    return;
                };
                if sent.send(envelope).is_err() {
                    return;
                }
            }
        });
        Lines {
            lines,
            held: HashMap::new(),
        }
    }

    /// The next line within `wait`; a notification is held for its
    /// principal and none is returned for it.
    fn line(&mut self, wait: Duration) -> Result<Option<Value>, String> {
        match self.lines.recv_timeout(wait) {
            Ok(envelope) => {
                if envelope["msg"].get("id").is_none() {
                    let to = envelope["to"].as_str().unwrap_or_default().to_owned();
                    self.held
                        .entry(to)
                        .or_default()
                        .push_back(envelope["msg"].to_string());
                    return Ok(None);
                }
                Ok(Some(envelope))
            }
            Err(RecvTimeoutError::Timeout) => Err("timed out".into()),
            Err(RecvTimeoutError::Disconnected) => Err("the channel closed its output".into()),
        }
    }

    /// Writes the request as `who` on `input`, one envelope per line, and
    /// waits for its reply, which must be addressed to `who`.
    fn call(&mut self, input: &mut impl Write, who: &str, request: &str) -> Result<String, String> {
        // A raw line break in JSON text is only whitespace (inside a string
        // it is escaped), so values stay exact.
        let request = request.replace(['\n', '\r'], " ");
        writeln!(
            input,
            "{{\"as\":{},\"msg\":{request}}}",
            serde_json::to_string(who).unwrap()
        )
        .map_err(|e| e.to_string())?;
        let deadline = Instant::now() + REPLY_WITHIN;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(envelope) = self.line(left)? else {
                continue;
            };
            if envelope["to"] != who {
                return Err(format!("a reply to {} for {who}", envelope["to"]));
            }
            return Ok(envelope["msg"].to_string());
        }
    }

    fn notification(&mut self, who: &str, wait: Duration) -> Result<Option<String>, String> {
        let deadline = Instant::now() + wait;
        loop {
            if let Some(text) = self.held.get_mut(who).and_then(VecDeque::pop_front) {
                return Ok(Some(text));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            match self.line(left) {
                Ok(None) => {}
                Ok(Some(envelope)) => return Err(format!("an unasked reply {envelope}")),
                Err(error) if error == "timed out" => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }
}

/// How a case's host starts: over the sources it names, or, as the desktop
/// starts it, from machine state with a default workspace folder.
#[derive(Clone)]
enum Start {
    Sources(Vec<(String, PathBuf)>, PathBuf),
    Machine(PathBuf, PathBuf),
}

impl Start {
    /// Refuses a start the helper would not make as the case says: given
    /// no `--source`, `artidir core` takes its sources from machine state,
    /// with the user's own default workspace folder as `main`.
    fn given(&self) -> Result<(), String> {
        match self {
            Start::Sources(sources, _) if sources.is_empty() => Err(
                "given no --source, artidir core takes main from machine state: a core with no source is not its to start".into(),
            ),
            _ => Ok(()),
        }
    }

    /// `artidir core` with `mode` and the flags that give its sources.
    fn command(&self, mode: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_artidir"));
        command.arg("core").args(mode);
        match self {
            Start::Sources(sources, state) => {
                for (id, root) in sources {
                    command
                        .arg("--source")
                        .arg(format!("{id}={}", root.display()));
                }
                command.arg("--state").arg(state);
            }
            Start::Machine(workspace, state) => {
                command
                    .arg("--state")
                    .arg(state)
                    .arg("--workspace")
                    .arg(workspace);
            }
        }
        command
    }
}

/// The helper, spawned over a case's sources.
struct Helper {
    child: Child,
    input: ChildStdin,
    lines: Lines,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Helper {
    fn spawn(start: &Start) -> Result<Helper, String> {
        start.given()?;
        let mut child = start
            .command(&["--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let input = child.stdin.take().ok_or("stdin")?;
        let lines = Lines::read(child.stdout.take().ok_or("stdout")?);
        Ok(Helper {
            child,
            input,
            lines,
        })
    }
}

impl Host for Helper {
    type Who = String;

    fn start(sources: &[(String, PathBuf)], state: &Path) -> Result<Helper, String> {
        Helper::spawn(&Start::Sources(sources.to_vec(), state.to_path_buf()))
    }

    fn start_machine(workspace: &Path, state: &Path) -> Result<Helper, String> {
        Helper::spawn(&Start::Machine(
            workspace.to_path_buf(),
            state.to_path_buf(),
        ))
    }

    /// The shell owns the channel; a guest is the instance `guest.open`
    /// returns on it. Nothing else is served here: a device, and a guest a
    /// device opens, are the device listener's.
    fn principal(&mut self, principal: &Value, roots: &[String]) -> Result<Option<String>, String> {
        if runner::device_of(principal).is_some() {
            return Ok(None);
        }
        match principal["kind"].as_str() {
            Some("shell") => Ok(Some("shell".to_owned())),
            Some("guest") => Ok(Some(runner::open_guest(self, principal, roots)?)),
            _ => Ok(None),
        }
    }

    fn call(&mut self, who: &String, request: &str) -> Result<String, String> {
        self.lines.call(&mut self.input, who, request)
    }

    fn shell(&mut self) -> String {
        "shell".to_owned()
    }

    fn notification(&mut self, who: &String, wait: Duration) -> Result<Option<String>, String> {
        self.lines.notification(who, wait)
    }
}

/// The device listener and, beside it, the helper for the shell's steps,
/// both over a case's sources and machine state; started only when the
/// case's principal is a device or a guest a device opens.
struct Listened {
    start: Start,
    shell: Option<Helper>,
    listener: Option<Child>,
    socket: Option<(TcpStream, Lines)>,
}

impl Drop for Listened {
    fn drop(&mut self) {
        if let Some((stream, _)) = &self.socket {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        if let Some(child) = &mut self.listener {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Listened {
    /// Starts the helper and the listener, connects as the device, and
    /// says hello with its secret.
    fn connect(&mut self) -> Result<(), String> {
        self.helper()?;
        let mut child = self
            .start
            .command(&["--listen", "127.0.0.1:0"])
            // Held open: the listener ends when its input closes.
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut stderr = BufReader::new(child.stderr.take().ok_or("stderr")?);
        self.listener = Some(child);
        let mut said = String::new();
        stderr.read_line(&mut said).map_err(|e| e.to_string())?;
        let address: SocketAddr = said
            .trim()
            .strip_prefix("artidir core: listening on ")
            .ok_or_else(|| format!("the listener said {said:?}"))?
            .parse()
            .map_err(|e| format!("{e}"))?;
        std::thread::spawn(move || {
            let mut rest = String::new();
            while stderr.read_line(&mut rest).is_ok_and(|n| n > 0) {
                rest.clear();
            }
        });
        let mut stream = TcpStream::connect(address).map_err(|e| e.to_string())?;
        writeln!(stream, "{}", json!({ "secret": runner::DEVICE_SECRET }))
            .map_err(|e| e.to_string())?;
        let lines = Lines::read(stream.try_clone().map_err(|e| e.to_string())?);
        self.socket = Some((stream, lines));
        Ok(())
    }
}

impl Listened {
    /// The shell's helper, started at its first use.
    fn helper(&mut self) -> Result<&mut Helper, String> {
        if self.shell.is_none() {
            self.shell = Some(Helper::spawn(&self.start)?);
        }
        self.shell.as_mut().ok_or_else(|| "no shell".to_owned())
    }
}

impl Host for Listened {
    type Who = String;

    fn start(sources: &[(String, PathBuf)], state: &Path) -> Result<Listened, String> {
        Ok(Listened {
            start: Start::Sources(sources.to_vec(), state.to_path_buf()),
            shell: None,
            listener: None,
            socket: None,
        })
    }

    fn start_machine(workspace: &Path, state: &Path) -> Result<Listened, String> {
        Ok(Listened {
            start: Start::Machine(workspace.to_path_buf(), state.to_path_buf()),
            shell: None,
            listener: None,
            socket: None,
        })
    }

    /// A device is `"device"` on its connection; a guest it opens is the
    /// instance `guest.open` returns there. Nothing else is served here.
    fn principal(&mut self, principal: &Value, roots: &[String]) -> Result<Option<String>, String> {
        if runner::device_of(principal).is_none() {
            return Ok(None);
        }
        self.connect()?;
        let device = "device".to_owned();
        match principal["kind"].as_str() {
            Some("device") => Ok(Some(device)),
            Some("guest") => Ok(Some(runner::open_guest_as(
                self, &device, principal, roots,
            )?)),
            _ => Ok(None),
        }
    }

    fn serves(&self, principal: &Value) -> bool {
        runner::device_of(principal).is_some()
    }

    fn call(&mut self, who: &String, request: &str) -> Result<String, String> {
        if who == "shell" {
            let shell = self.helper()?;
            return shell.lines.call(&mut shell.input, who, request);
        }
        let (stream, lines) = self.socket.as_mut().ok_or("not connected")?;
        lines.call(stream, who, request)
    }

    fn shell(&mut self) -> String {
        "shell".to_owned()
    }

    fn notification(&mut self, who: &String, wait: Duration) -> Result<Option<String>, String> {
        if who == "shell" {
            let shell = self.helper()?;
            return shell.lines.notification(who, wait);
        }
        let (_, lines) = self.socket.as_mut().ok_or("not connected")?;
        lines.notification(who, wait)
    }
}

#[test]
fn level_a_over_the_helper_channel() {
    runner::level_a::<Helper>(
        "level A over the helper",
        "hosts/cli/tests/conformance-pending.json",
    );
}

#[test]
fn level_a_over_the_device_listener() {
    runner::level_a::<Listened>(
        "level A over the device listener",
        "hosts/cli/tests/conformance-pending.json",
    );
}
