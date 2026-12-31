//! The program's tests. They live inside the crate because only a test
//! build of it (`cfg(test)`) can put a stand-in in the place of `curl` or a
//! keychain's tool, send a request to a loopback address, or type at a
//! terminal: the program as released has none of these seams.
//!
//! No test reaches the network, the user's keychain, a Secret Service, the
//! user's own folders, or a workspace: each runs in a scratch folder that
//! is removed however the test ends, with stand-ins written into it.

mod commands;
mod grammar;
mod lab;
mod loopback;
mod send;
mod stop;
mod tty;

use crate::curl::Origin;
use crate::program::Program;
use crate::terminal::{Questions, Terminal, edit};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

/// A step of preparing a request, where a child of the test binary may
/// stop itself as a program ended there would be (`stop.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The body is read from the caller.
    BodyRead = 1,
    /// The key is read from its store.
    KeyRead,
    /// Half of what `curl` will read first is written where it reads it:
    /// the body, when there is one.
    Half,
    /// The body is all written where `curl` will read it.
    BodyWritten,
    /// The configuration is all in its pipe, of which only the reading end
    /// is open.
    ConfigWritten,
    /// The line `begun` is in the log.
    Begun,
    /// `curl` is started.
    Started,
}

thread_local! {
    /// The most a pipe takes in this test's thread, as a system short of
    /// room for pipes gives; `None`, as in every test but one of a smaller
    /// pipe, is what the system gives.
    pub(crate) static PIPE_ROOM: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

thread_local! {
    /// What a test does, by its path, to the file a body no pipe holds is
    /// written to, between making it and opening it again to be read: what
    /// another program running as the user could do there.
    pub(crate) static BETWEEN: std::cell::Cell<Option<fn(&std::path::Path)>> =
        const { std::cell::Cell::new(None) };
}

thread_local! {
    /// Whether `process::no_cores` lowers this process's core limit. The
    /// limit is the whole process's, a child is started with it, and only
    /// root raises it again: so in a test build only the test that checks
    /// it asks, in a child of its own, and every other test leaves the
    /// test binary's limit as the system gave it, for that child to start
    /// with.
    pub(crate) static CORES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The step this process stops itself at; 0, as in every test but a child
/// of `stop.rs`, is none.
pub(crate) static STOP: AtomicU8 = AtomicU8::new(0);

/// Ends this process at once, as `SIGKILL` from outside would, when it is
/// to stop at `step`: no destructor runs and nothing is flushed.
pub(crate) fn stop(step: Step) {
    if STOP.load(Ordering::SeqCst) == step as u8 {
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL);
        loop {
            std::thread::park();
        }
    }
}

/// What a test build puts in the program's place.
#[derive(Default)]
pub(crate) struct LabSeams {
    pub curl: Option<PathBuf>,
    pub security: Option<PathBuf>,
    pub secret_tool: Option<PathBuf>,
    /// A loopback origin over HTTP, for the test that runs the real `curl`.
    pub origin: Option<String>,
    /// What the user types at the terminal, prompt after prompt.
    pub typed: Option<Vec<Vec<u8>>>,
}

impl LabSeams {
    pub fn program(&self, program: Program) -> Option<PathBuf> {
        match program {
            Program::Curl => self.curl.clone(),
            Program::Security => self.security.clone(),
            Program::SecretTool => self.secret_tool.clone(),
        }
    }

    pub fn origin(&self) -> Option<Origin> {
        self.origin.as_ref().map(|url| Origin {
            url: url.clone(),
            proto: "=http",
        })
    }

    pub fn terminal(&self) -> Option<Box<dyn Terminal>> {
        self.typed
            .clone()
            .map(|lines| Box::new(Typed { lines }) as Box<dyn Terminal>)
    }
}

/// A terminal a test types at.
struct Typed {
    lines: Vec<Vec<u8>>,
}

impl Terminal for Typed {
    fn quiet(&mut self) -> Result<Box<dyn Questions + '_>, crate::problem::Problem> {
        Ok(Box::new(self))
    }
}

impl Questions for &mut Typed {
    fn hidden(&mut self, _prompt: &str) -> Result<crate::secret::Secret, crate::problem::Problem> {
        let line = if self.lines.is_empty() {
            Vec::new()
        } else {
            self.lines.remove(0)
        };
        edit(line.into_iter()).ok_or_else(|| {
            crate::problem::Problem::refused("cancelled", "no key was typed; nothing was kept")
        })
    }
}
