//! Asking for a key at the terminal without echo, for every store: a
//! keychain's own tool is never the one that asks, since `security`'s
//! prompt keeps 128 characters of what is typed.
//!
//! The terminal is put in a mode that neither echoes nor turns `^C` into a
//! signal, once, for both of `add`'s questions, so artidir-keys reads each
//! key itself: `^C` and `^D` give up, the erase keys erase, and the return
//! key ends the line. Echo stays off from the first question to the end of
//! the last, so nothing typed or pasted between them is shown, and the
//! terminal is put back as it was however the questions end.
//!
//! What is typed before the first question is dropped as echo goes off: it
//! was shown as it came. What is typed after the last answer's return is
//! dropped as echo comes back, so no part of a key goes on to the shell to
//! be shown or run. A line typed ahead of the second question, as a key
//! pasted twice, is the second answer, and an empty line answers nothing.

use crate::limits::KEY_MAX_BYTES;
use crate::problem::Problem;
use crate::secret::Secret;
use rustix::termios::{self, LocalModes, OptionalActions, SpecialCodeIndex, Termios};
use std::fs::File;
use std::io::{Read, Write};

/// Where a key is asked for.
pub trait Terminal {
    /// Turns echo off for every question asked of what it gives, until
    /// that is dropped.
    fn quiet(&mut self) -> Result<Box<dyn Questions + '_>, Problem>;
}

/// Questions asked in one span without echo.
pub trait Questions {
    /// Shows `prompt` and reads one line, not echoed.
    fn hidden(&mut self, prompt: &str) -> Result<Secret, Problem>;
}

/// The line typed, from the bytes as they come: `None` when the typing
/// gave up, with `^C` or `^D`, or ended before a return. A return with
/// nothing before it is passed over: an empty line answers nothing, so
/// the line feed of a pasted line's CR LF is not taken for an answer.
pub fn edit(bytes: impl Iterator<Item = u8>) -> Option<Secret> {
    let mut line = Secret::with_capacity(KEY_MAX_BYTES + 2);
    let mut kept: Vec<u8> = Vec::with_capacity(KEY_MAX_BYTES + 2);
    let mut done = false;
    for b in bytes {
        match b {
            b'\r' | b'\n' if kept.is_empty() => {}
            b'\r' | b'\n' => {
                done = true;
                break;
            }
            0x03 | 0x04 => break,
            0x7f | 0x08 => {
                if let Some(last) = kept.last_mut() {
                    *last = 0;
                }
                kept.pop();
            }
            0x15 => kept.fill(0),
            _ if kept.len() <= KEY_MAX_BYTES => kept.push(b),
            _ => {}
        }
        if b == 0x15 {
            kept.clear();
        }
    }
    if done {
        line.extend(&kept);
    }
    kept.fill(0);
    std::hint::black_box(&kept);
    done.then_some(line)
}

/// The terminal the user types at: `/dev/tty`.
pub struct Tty;

/// The terminal without echo; dropped, it is as it was, with what was
/// typed and not read dropped.
struct Quiet {
    tty: File,
    old: Termios,
}

impl Drop for Quiet {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(&self.tty, OptionalActions::Flush, &self.old);
    }
}

impl Terminal for Tty {
    fn quiet(&mut self) -> Result<Box<dyn Questions + '_>, Problem> {
        let no_tty = |e: &dyn std::fmt::Display| {
            Problem::refused(
                "no_terminal",
                format!("artidir-keys asks for a key at the terminal, and found none: {e}"),
            )
        };
        let tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .map_err(|e| no_tty(&e))?;
        let old = termios::tcgetattr(&tty).map_err(|e| no_tty(&e))?;
        let mut quiet = old.clone();
        quiet
            .local_modes
            .remove(LocalModes::ECHO | LocalModes::ICANON | LocalModes::ISIG);
        quiet.special_codes[SpecialCodeIndex::VMIN] = 1;
        quiet.special_codes[SpecialCodeIndex::VTIME] = 0;
        termios::tcsetattr(&tty, OptionalActions::Flush, &quiet).map_err(|e| no_tty(&e))?;
        Ok(Box::new(Quiet { tty, old }))
    }
}

impl Questions for Quiet {
    fn hidden(&mut self, prompt: &str) -> Result<Secret, Problem> {
        let mut tty = &self.tty;
        let _ = tty.write_all(prompt.as_bytes());
        // One byte at a time, on purpose: what is typed after the return
        // belongs to the next question, and a buffer would take it.
        #[allow(clippy::unbuffered_bytes)]
        let line = edit(tty.bytes().map_while(Result::ok));
        let _ = tty.write_all(b"\n");
        line.ok_or_else(|| Problem::refused("cancelled", "no key was typed; nothing was kept"))
    }
}
