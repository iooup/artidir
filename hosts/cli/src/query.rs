//! Starts `artidir-query` (`query/README.md`) for a statement the core
//! allowed (decision 61): the one place that names the program.

use artidir_core::limits::{QUERY_RESULT_MAX_BYTES, QUERY_SQL_MAX_BYTES};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The most this reads of an answer: the most rows hold, and room for the
/// words around them.
const ANSWER_MAX_BYTES: u64 = QUERY_RESULT_MAX_BYTES + QUERY_SQL_MAX_BYTES;

/// How often a run is asked whether it goes on: what the listener takes to
/// see a device's record change (`spec/api.md` §1).
const LOOK: Duration = Duration::from_millis(100);

/// The program beside this one, links followed, as an app's bundle and a
/// build place it; none where it is not there.
pub fn program() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?.canonicalize().ok()?;
    let program = own.with_file_name("artidir-query");
    program.is_file().then_some(program)
}

/// Gives `request` to one run of `program` and answers what it wrote; ends
/// it once `within` has passed, or `goes_on` says no, with an error of the
/// kind `TimedOut`. It gets no environment and no argument.
pub fn run(
    program: &Path,
    request: &[u8],
    within: Duration,
    goes_on: &dyn Fn() -> bool,
) -> Result<Vec<u8>> {
    let end = Instant::now() + within;
    let mut child = Command::new(program)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let answer = std::thread::scope(|scope| {
        scope.spawn(move || {
            // A program that ended before it read all says why in its exit.
            let _ = stdin.map(|mut pipe| pipe.write_all(request));
        });
        let (done, answered) = mpsc::channel();
        scope.spawn(move || {
            let mut answer = Vec::new();
            let read = stdout.map_or(Ok(0), |pipe| {
                pipe.take(ANSWER_MAX_BYTES).read_to_end(&mut answer)
            });
            let _ = done.send(read.map(|_| answer));
        });
        let answer = loop {
            let left = end.saturating_duration_since(Instant::now());
            match answered.recv_timeout(left.min(LOOK)) {
                Err(RecvTimeoutError::Timeout) if !left.is_zero() && goes_on() => {}
                answer => break answer,
            }
        };
        if answer.is_err() {
            // Both threads end with it: its pipes close.
            let _ = child.kill();
        }
        answer
    });
    let status = child.wait()?;
    let answer = answer.map_err(|_| Error::from(ErrorKind::TimedOut))??;
    if status.success() {
        Ok(answer)
    } else {
        Err(Error::other(format!("it ended with {status}")))
    }
}

#[cfg(test)]
mod tests {
    // Test code: a failed expectation is the failure.
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    /// A run ends at the first no, long before its time is up, so a request
    /// that was stopped leaves no program reading for it.
    #[test]
    fn a_run_ends_once_its_request_does_not_go_on() {
        let program = std::env::temp_dir().join(format!("artidir-query-{}", std::process::id()));
        // Written by a program of its own: Linux runs no file that is open
        // to write, as a program another test starts meanwhile would leave
        // one this process wrote.
        let write = "printf '#!/bin/sh\\nexec /bin/sleep 20\\n' > \"$0\" && chmod 700 \"$0\"";
        let mut sh = Command::new("/bin/sh");
        assert!(
            sh.args(["-c", write])
                .arg(&program)
                .status()
                .unwrap()
                .success()
        );
        let began = Instant::now();
        let ended = run(&program, b"{}", Duration::from_secs(20), &|| false).unwrap_err();
        std::fs::remove_file(&program).unwrap();
        assert_eq!(ended.kind(), ErrorKind::TimedOut);
        assert!(began.elapsed() < Duration::from_secs(10));
    }
}
