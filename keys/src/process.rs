//! Starting `curl` or a keychain's tool, and bounding it: it runs in a
//! process group of its own, with what it writes read up to a bound, and a
//! time it must end within. Past either bound its group is ended, and it
//! is waited for, so no process of it is left behind. What it reads is
//! all written before it starts, so a program that starts has all of it,
//! whatever becomes of this process after: nothing is written to a
//! program once it runs.

use crate::secret::Secret;
use rustix::io::FdFlags;
use rustix::process::{Pid, Resource, Rlimit, Signal, kill_process_group, setrlimit};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How a program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Exited(ExitStatus),
    /// It wrote more than its bound, and was ended.
    TooMuch,
    /// It did not end within its time, and was ended.
    TimedOut,
}

/// What it wrote, and how it ended.
pub struct Finished {
    pub ended: Ended,
    /// What it wrote on its standard output, at most one byte past the
    /// bound.
    pub out: Secret,
    /// What it wrote on its error output, at most its bound.
    pub err: Secret,
}

/// The bounds of one run.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub out_max: usize,
    pub err_max: usize,
    pub within: Duration,
}

enum Event {
    Out(Secret, bool),
    Err(Secret),
}

/// A pipe whose bytes are all written and whose writing end is closed:
/// what reads it reads all of them, then its end, whatever becomes of the
/// process that wrote them. It is read on a descriptor of its own, above
/// the three standard ones, by the path [`Filled::path`] gives.
pub struct Filled(OwnedFd);

impl Filled {
    /// A pipe holding `bytes`, or `None` when a pipe here holds fewer: it
    /// is written without waiting, so it is filled only with what the
    /// system holds for it, and nothing else ever writes to it. Both ends
    /// are closed when a program starts, until [`run`] leaves the reading
    /// end open for the one it starts.
    pub fn new(bytes: &[u8]) -> std::io::Result<Option<Filled>> {
        #[cfg(test)]
        if crate::tests::PIPE_ROOM
            .with(std::cell::Cell::get)
            .is_some_and(|room| bytes.len() > room)
        {
            return Ok(None);
        }
        let (reader, mut writer) = std::io::pipe()?;
        let reader = rustix::io::fcntl_dupfd_cloexec(&reader, 3)?;
        rustix::io::ioctl_fionbio(&writer, true)?;
        match write_halves(&mut writer, bytes) {
            Ok(()) => Ok(Some(Filled(reader))),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Where the program it is given to reads it.
    pub fn path(&self) -> String {
        format!("/dev/fd/{}", self.0.as_raw_fd())
    }
}

impl From<Filled> for OwnedFd {
    fn from(filled: Filled) -> OwnedFd {
        filled.0
    }
}

/// Writes all of `bytes`, the first half and then the rest: a test build
/// may stop between them (`tests::Step::Half`).
pub fn write_halves(writer: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    let (first, rest) = bytes.split_at(bytes.len() / 2);
    writer.write_all(first)?;
    #[cfg(test)]
    crate::tests::stop(crate::tests::Step::Half);
    writer.write_all(rest)
}

/// What a program is given to read.
pub enum Feed {
    /// Nothing: its standard input is `/dev/null`.
    Nothing,
    /// These bytes on its standard input, a pipe they fill.
    Stdin(Secret),
    /// What `curl` reads, all of it written before it starts: `config`,
    /// and `stdin`, a filled pipe or a file whose writing is done, or,
    /// with none, `/dev/null`.
    Finished {
        config: Filled,
        stdin: Option<OwnedFd>,
    },
}

fn end_group(pid: Pid, child: &mut Child) {
    let _ = kill_process_group(pid, Signal::KILL);
    let _ = child.kill();
    let _ = child.wait();
}

/// Turns core files off for this process and all it starts, `curl` and a
/// keychain's tool among them: the soft and the hard limit both 0, which
/// only root could raise again. A core of any of them could hold a key. A
/// system that refuses leaves the limit as it was.
pub fn no_cores() {
    #[cfg(test)]
    if !crate::tests::CORES.with(std::cell::Cell::get) {
        return;
    }
    let _ = setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    );
}

/// Starts `command` in a process group of its own, gives it `feed`, and
/// reads what it writes within `bounds`.
pub fn run(mut command: Command, feed: Feed, bounds: Bounds) -> std::io::Result<Finished> {
    let (reader, stdin) = match feed {
        Feed::Nothing => (None, None),
        Feed::Stdin(input) => {
            let filled = Filled::new(input.as_bytes())?
                .ok_or_else(|| std::io::Error::other("its input is more than a pipe here holds"))?;
            (None, Some(OwnedFd::from(filled)))
        }
        Feed::Finished { config, stdin } => (Some(config.0), stdin),
    };
    command
        .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    if let Some(reader) = &reader {
        // Left open across the start for this program alone: the program
        // starts nothing else while it is, from one thread. The test
        // binary runs its tests on threads of one process, and a program
        // another test starts in that moment inherits it as well.
        rustix::io::fcntl_setfd(reader, FdFlags::empty())?;
    }
    let spawned = command.spawn();
    // Only `curl` reads a pipe of its own: a keychain's tool reads none.
    #[cfg(test)]
    if spawned.is_ok() && reader.is_some() {
        crate::tests::stop(crate::tests::Step::Started);
    }
    // What it reads is its own: this process keeps no descriptor of it,
    // the standard input the command was given among them.
    drop(reader);
    drop(command);
    let mut child = spawned?;
    let pid = Pid::from_child(&child);
    let (tx, rx) = mpsc::channel::<Event>();
    let out_pipe = child.stdout.take();
    let out_tx = tx.clone();
    let out_max = bounds.out_max;
    std::thread::spawn(move || {
        let mut out = Secret::with_capacity(out_max.saturating_add(1).min(1 << 20));
        let mut too_much = false;
        if let Some(mut pipe) = out_pipe {
            let mut chunk = [0u8; 65536];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let room = out_max + 1 - out.len();
                        out.extend(&chunk[..n.min(room)]);
                        if out.len() > out_max {
                            too_much = true;
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            chunk.fill(0);
            std::hint::black_box(&chunk);
        }
        let _ = out_tx.send(Event::Out(out, too_much));
    });
    let err_pipe = child.stderr.take();
    let err_max = bounds.err_max;
    std::thread::spawn(move || {
        // Room for all the bound keeps, so the bytes are never moved.
        let mut err = Secret::with_capacity(err_max);
        if let Some(mut pipe) = err_pipe {
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let room = err_max.saturating_sub(err.len());
                        err.extend(&chunk[..n.min(room)]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            chunk.fill(0);
            std::hint::black_box(&chunk);
        }
        let _ = tx.send(Event::Err(err));
    });

    let deadline = Instant::now() + bounds.within;
    let mut out: Option<Secret> = None;
    let mut err: Option<Secret> = None;
    let mut too_much = false;
    let take = |event: Event,
                out: &mut Option<Secret>,
                err: &mut Option<Secret>,
                too_much: &mut bool| match event {
        Event::Out(bytes, more) => {
            *too_much |= more;
            *out = Some(bytes);
        }
        Event::Err(bytes) => *err = Some(bytes),
    };
    let mut ended = loop {
        while let Ok(event) = rx.try_recv() {
            take(event, &mut out, &mut err, &mut too_much);
        }
        if too_much {
            end_group(pid, &mut child);
            break Ended::TooMuch;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ended::Exited(status),
            Ok(None) => {}
            Err(e) => {
                end_group(pid, &mut child);
                return Err(e);
            }
        }
        if Instant::now() >= deadline {
            end_group(pid, &mut child);
            break Ended::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    // What it wrote before it ended. Should a process it left keep a pipe
    // open, its group still exists, and is ended.
    let grace = Instant::now() + Duration::from_secs(2);
    while out.is_none() || err.is_none() {
        let left = grace.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(event) => take(event, &mut out, &mut err, &mut too_much),
            Err(_) => {
                let _ = kill_process_group(pid, Signal::KILL);
                break;
            }
        }
    }
    if too_much && matches!(ended, Ended::Exited(_)) {
        ended = Ended::TooMuch;
    }
    Ok(Finished {
        ended,
        out: out.unwrap_or_else(|| Secret::new(Vec::new())),
        err: err.unwrap_or_else(|| Secret::new(Vec::new())),
    })
}
