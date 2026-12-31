//! A lab for the companion's tests: a scratch folder holding a workspace,
//! machine state, the companion's own folder, a folder for the service's
//! file, a stand-in for the service manager, and a home folder; the
//! companion is run with its environment cleared and each place set to
//! one of these. Nothing here reaches the user's own folders or system.

#![allow(dead_code)]

use artidir_run::artidir::Artidir;
use artidir_run::commands::Context;
use artidir_run::install::{Install, Manager};
use artidir_run::service::{AT_ONCE, Runs, Service};
use serde_json::Value;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// The `artidir` stand-in the companion asks, which
/// `hosts/cli/tests/skills/run_standin.rs` holds to the real command.
pub fn standin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/standin/artidir")
}

/// The skill's `run/run.sh`, with `command` as its task.
pub fn run_sh(command: &str) -> String {
    let template = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.agents/skills/artidir/agent-templates/run/run.sh"),
    )
    .unwrap();
    assert!(template.contains("{{COMMAND}}"));
    template.replace("{{COMMAND}}", command)
}

/// What each test agent runs: it writes the run's id, one line a run.
pub const COUNTS: &str = "printf '%s\\n' \"$ARTIDIR_RUN\" >> state/starts";

/// What a test agent runs to wait until its test lets it go on, by
/// writing `state/release`. Should nothing end it, it ends by itself,
/// failed: once its folder is gone, or after 3000 looks, a minute or more,
/// past any wait of `until`.
pub const WAITS: &str = "n=0\nwhile [ ! -e state/release ]; do\n  [ -d state ] && [ \"$n\" -lt 3000 ] || exit 1\n  n=$((n + 1))\n  sleep 0.02\ndone";

pub struct Lab {
    pub root: PathBuf,
    serving: Vec<Child>,
}

impl Lab {
    pub fn new() -> Lab {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("artidir-run-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let root = std::fs::canonicalize(&path).unwrap();
        for dir in ["ws", "state", "companion", "services", "h", "elsewhere"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let manager = root.join("manager");
        std::fs::write(
            &manager,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n",
                root.join("manager.log").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&manager, std::fs::Permissions::from_mode(0o755)).unwrap();
        let asked = root.join("asked");
        std::fs::write(
            &asked,
            format!(
                "#!/bin/sh\nARTIDIR_STATE_DIR='{0}/state' ARTIDIR_WORKSPACE='{0}/ws' exec '{1}' \"$@\"\n",
                root.display(),
                standin().display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&asked, std::fs::Permissions::from_mode(0o755)).unwrap();
        Lab {
            root,
            serving: Vec::new(),
        }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn ws(&self, rel: &str) -> PathBuf {
        self.root.join("ws").join(rel)
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("companion")
    }

    /// Writes `text` at `rel` below the lab, making the folders above it.
    pub fn file(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap_or_default()
    }

    /// An agent at `ws/agents/<name>` with `fills`, running `command`.
    pub fn agent(&self, name: &str, fills: &str, command: &str) -> PathBuf {
        let at = format!("ws/agents/{name}");
        self.file(
            &format!("{at}/arti.json"),
            &format!(
                "{{\n  \"arti\": 2,\n  \"name\": \"{name}\",\n  \"agent\": {{\n    \"fills\": [{fills}],\n    \"where\": \"this-mac\",\n    \"runner\": \"by hand: sh run/run.sh\"\n  }}\n}}\n"
            ),
        );
        self.file(&format!("{at}/run/run.sh"), &run_sh(command));
        self.file(&format!("{at}/TASK.md"), "Do the task.\n");
        self.ws(&format!("agents/{name}"))
    }

    /// An app at `<source>/apps/<name>` with an outbox and its receipts.
    pub fn app(&self, source: &str, name: &str) {
        let at = format!("{source}/apps/{name}");
        self.file(&format!("{at}/app.html"), "<!doctype html><p>app</p>");
        self.file(
            &format!("{at}/arti.json"),
            r#"{"arti":2,"outbox":{"folder":"outbox","receipts":"receipts.json"}}"#,
        );
        std::fs::create_dir_all(self.root.join(format!("{at}/data/outbox"))).unwrap();
    }

    /// How many runs of the agent at `folder` began, by its own record.
    pub fn starts(&self, folder: &Path) -> Vec<String> {
        std::fs::read_to_string(folder.join("state/starts"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn command(&self, program: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .env("HOME", self.path("h"))
            .env("PATH", "/usr/bin:/bin")
            .env("ARTIDIR_RUN_HOME", self.home())
            .env("ARTIDIR", standin())
            .env("ARTIDIR_STATE_DIR", self.path("state"))
            .env("ARTIDIR_WORKSPACE", self.path("ws"))
            .env("ARTIDIR_RUN_SERVICE_DIR", self.path("services"))
            .env("ARTIDIR_RUN_SERVICE_MANAGER", self.path("manager"))
            .stdin(Stdio::null());
        command
    }

    /// `artidir-run <args>`, every place set to the lab's.
    pub fn run(&self, args: &[&str]) -> Output {
        self.command(Path::new(env!("CARGO_BIN_EXE_artidir-run")), args)
            .output()
            .unwrap()
    }

    /// `<program> <args>`, the companion's own binary at another place.
    pub fn run_from(&self, program: &Path, args: &[&str]) -> Output {
        self.command(program, args).output().unwrap()
    }

    /// `artidir-run <args>` asking `artidir` as the program at `artidir`.
    pub fn run_asking(&self, artidir: &Path, args: &[&str]) -> Output {
        self.command(Path::new(env!("CARGO_BIN_EXE_artidir-run")), args)
            .env("ARTIDIR", artidir)
            .output()
            .unwrap()
    }

    /// `artidir-run status --json`.
    pub fn status(&self) -> Value {
        let out = self.run(&["status", "--json"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// Starts `artidir-run serve`, stopped when the lab is dropped.
    pub fn serve(&mut self) -> usize {
        let child = self
            .command(Path::new(env!("CARGO_BIN_EXE_artidir-run")), &["serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.serving.push(child);
        self.serving.len() - 1
    }

    /// Stops the `serve` started as `n`.
    pub fn stop(&mut self, n: usize) {
        let child = &mut self.serving[n];
        let _ = child.kill();
        let _ = child.wait();
    }

    /// The `artidir` a service that runs in the test's own process asks: the
    /// stand-in, given the lab's places.
    pub fn asked(&self) -> PathBuf {
        self.path("asked")
    }

    /// The service as a library, given the lab's places: each look at a
    /// time the test names.
    pub fn service(&self) -> Service {
        Service::new(
            self.home(),
            Artidir {
                program: self.asked(),
            },
            self.runs(),
            AT_ONCE,
        )
    }

    pub fn runs(&self) -> Runs {
        let env: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), self.path("h").into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("ARTIDIR_STATE_DIR".into(), self.path("state").into()),
            ("ARTIDIR_WORKSPACE".into(), self.path("ws").into()),
        ];
        Runs {
            shell: PathBuf::from("/bin/sh"),
            env,
        }
    }

    /// The commands' context, for a test of the library.
    pub fn context(&self, uid: u32) -> Context {
        Context {
            home: self.home(),
            artidir: Artidir { program: standin() },
            runs: self.runs(),
            install: Install {
                manager: if cfg!(target_os = "macos") {
                    Manager::Launchd
                } else {
                    Manager::Systemd
                },
                dir: self.path("services"),
                program: self.path("manager"),
                exe: PathBuf::from("/opt/artidir-run/artidir-run"),
                home: self.home(),
                env: Vec::new(),
                uid,
            },
            uid,
            cwd: self.root.clone(),
        }
    }

    /// The copies the companion keeps, each the folder a run starts in,
    /// sorted.
    pub fn copies(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for id in std::fs::read_dir(self.home().join("copies"))
            .into_iter()
            .flatten()
        {
            let id = id.unwrap().path();
            if id.is_dir() {
                for copy in std::fs::read_dir(id).unwrap() {
                    let copy = copy.unwrap().path();
                    if copy.is_dir() {
                        out.push(copy);
                    }
                }
            }
        }
        out.sort();
        out
    }

    /// The one copy the companion keeps.
    pub fn copy(&self) -> PathBuf {
        let copies = self.copies();
        assert_eq!(copies.len(), 1, "{copies:?}");
        copies.into_iter().next().unwrap()
    }

    /// The names in the agent's `runs/`, sorted.
    pub fn records(&self, folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder.join("runs"))
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Lab {
    /// Ends each run of the lab's agents still going, with its process
    /// group, whatever way its test ended: a run holds its agent's lock,
    /// whose `pid` is the run's, and leads a group of its own. A process
    /// that is not that run, `/bin/sh` running a `run/run.sh` of this lab,
    /// is left alone.
    fn end_runs(&self) {
        let Ok(agents) = std::fs::read_dir(self.ws("agents")) else {
            return;
        };
        let mine = format!("{}/", self.root.display());
        for agent in agents.flatten() {
            let Ok(pid) = std::fs::read_to_string(agent.path().join("state/lock/pid")) else {
                continue;
            };
            let pid = pid.trim();
            if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(seen) = Command::new("ps")
                .args(["-ww", "-o", "pgid=", "-o", "command=", "-p", pid])
                .output()
            else {
                continue;
            };
            let seen = text(&seen.stdout);
            let Some((group, command)) = seen.trim().split_once(char::is_whitespace) else {
                continue;
            };
            let script = command.trim().strip_prefix("/bin/sh ").unwrap_or_default();
            if group != pid || !script.starts_with(&mine) || !script.ends_with("/run/run.sh") {
                continue;
            }
            let _ = Command::new("/bin/sh")
                .args(["-c", "kill -KILL -- \"-$1\"", "sh", pid])
                .status();
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        for child in &mut self.serving {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.end_runs();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `at` seconds after `t0`.
pub fn at(t0: SystemTime, seconds: u64) -> SystemTime {
    t0 + Duration::from_secs(seconds)
}

/// Waits, at most ten seconds, until `done` holds: for what another
/// process does, never for a rhythm or a gap.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "waited ten seconds for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the tests run as root, which every permission passes.
pub fn root() -> bool {
    use std::os::unix::fs::MetadataExt;
    let probe = std::env::temp_dir().join(format!("artidir-run-uid-{}", std::process::id()));
    std::fs::write(&probe, "").unwrap();
    let uid = std::fs::metadata(&probe).unwrap().uid();
    let _ = std::fs::remove_file(&probe);
    uid == 0
}
