//! The log of uses: for each `send` that named a bound key, a line
//! `begun` written before `curl` is started, so a request never goes out
//! unlogged, and a line of what came of it, the two sharing their `use`;
//! a send refused before `curl` has the second line alone. Each holds the
//! time, the key's name, the method, the host, the path without its
//! query, the status, the sizes, what came of it, and who it was for as
//! declared. Never a header and never a body. Once it grows past
//! [`CUT_AT`] bytes it is cut to its newest lines: at most `LOG_KEPT` of
//! them, and at most [`KEEP_BYTES`] bytes. A cut that fails leaves the
//! line written, and is said; a line always starts a line of its own.

use crate::folder::Folder;
use crate::limits::{FILE_MAX_BYTES, LOG_KEPT};
use crate::problem::Problem;
use serde_json::{Value, json};
use std::time::Duration;

/// The file.
pub const FILE: &str = "log";
/// Its lock, held while a line is added and while it is cut.
const LOCK: &str = ".log.lock";
/// Past this size the log is cut to its newest lines.
pub const CUT_AT: u64 = 1_048_576;
/// What a cut keeps at most, in bytes.
pub const KEEP_BYTES: usize = 524_288;
/// How long a line waits for another use that holds the log.
pub const WAIT: Duration = Duration::from_secs(5);

/// One use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// The same in a send's two lines: 16 hex digits.
    pub id: String,
    pub at: String,
    pub name: String,
    pub method: String,
    pub host: String,
    /// The path without its query.
    pub path: String,
    pub status: Option<u16>,
    /// The bytes of the body sent, and of the answer's body.
    pub sent: u64,
    pub received: u64,
    /// `begun`, then `done`, `answered`, `withheld`, `too_large`,
    /// `timed_out`, or `failed`; or `refused` alone.
    pub outcome: &'static str,
    /// Why, when it did not end with an answer.
    pub why: Option<&'static str>,
    /// Who it was for, as declared: `--for`, `ARTIDIR_BY`, `ARTIDIR_RUN`.
    pub for_ref: Option<String>,
    pub by: Option<String>,
    pub run: Option<String>,
}

impl Use {
    pub fn json(&self) -> Value {
        json!({
            "use": self.id,
            "at": self.at,
            "name": self.name,
            "method": self.method,
            "host": self.host,
            "path": self.path,
            "status": self.status,
            "sent": self.sent,
            "received": self.received,
            "outcome": self.outcome,
            "why": self.why,
            "for": self.for_ref,
            "by": self.by,
            "run": self.run,
        })
    }
}

/// Adds `entry` to the log, and cuts it once it has grown past
/// [`CUT_AT`] bytes. Waits at most [`WAIT`] for another use that holds it.
/// An error is a line not written; a cut that fails once the line is
/// written is not one, and comes back as `Ok(Some(..))`, to be said.
pub fn add(folder: &Folder, entry: &Use) -> Result<Option<Problem>, Problem> {
    let _lock = folder.lock_within(LOCK, WAIT)?;
    let line = entry.json().to_string() + "\n";
    let size = folder.append_line(FILE, line.as_bytes())?;
    if size > CUT_AT {
        return Ok(cut(folder).err());
    }
    Ok(None)
}

/// Cuts the log to its newest lines: at most [`LOG_KEPT`], within
/// [`KEEP_BYTES`].
fn cut(folder: &Folder) -> Result<(), Problem> {
    let Some(bytes) = folder.read_tail(FILE, CUT_AT)? else {
        return Ok(());
    };
    let lines: Vec<&[u8]> = bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .collect();
    // The newest line always, then older ones while both bounds hold.
    let mut start = lines.len().saturating_sub(1);
    let mut kept = lines.last().map_or(0, |l| l.len() + 1);
    while start > 0 && lines.len() - start < LOG_KEPT && kept + lines[start - 1].len() < KEEP_BYTES
    {
        start -= 1;
        kept += lines[start].len() + 1;
    }
    let mut out = Vec::with_capacity(kept);
    for l in &lines[start..] {
        out.extend_from_slice(l);
        out.push(b'\n');
    }
    folder.replace(FILE, &out)?;
    Ok(())
}

/// Each use the log holds, oldest first: the lines that are JSON objects,
/// in its last `FILE_MAX_BYTES` bytes.
pub fn read(folder: Option<&Folder>) -> Result<Vec<Value>, Problem> {
    let Some(folder) = folder else {
        return Ok(Vec::new());
    };
    let Some(bytes) = folder.read_tail(FILE, FILE_MAX_BYTES)? else {
        return Ok(Vec::new());
    };
    Ok(bytes
        .split(|b| *b == b'\n')
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
        .filter(Value::is_object)
        .collect())
}
