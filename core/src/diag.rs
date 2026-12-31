//! `core/diag`: what guests and MCP Apps views report about themselves
//! (`spec/refs-and-storage.md` §9, decision 20): uncaught errors, rejected
//! promises, blocked requests. Machine state, one bounded log per app, one
//! file per entry so several artidir processes append without a protocol;
//! at most `DiagnosticsMaxEntries` entries per app, oldest first out.
//!
//! Layout: `diagnostics/<key>/<ms, 16 digits>-<16 hex>.json`, where the key
//! digests the app's source root and Ref, so an entry never follows a Ref
//! into another workspace. Entries are untrusted text, capped at
//! `DiagnosticMessageMaxBytes`, and never parsed as instructions.

use crate::clock::{from_unix_ms, unix_ms};
use crate::ctx::Ctx;
use crate::fsroot::{self, EntryKind, FsError, Root};
use crate::limits::Limit;
use crate::limits::as_usize;
use crate::refs::{OwnRoot, Ref, Rel, SourceId};
use crate::store::{self, NoHistory, Revision, random_u64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::SystemTime;

/// The longest `source` kept, in bytes (`spec/limits.md`).
const SOURCE_MAX_BYTES: usize = crate::limits::DIAGNOSTIC_SOURCE_MAX_BYTES as usize;
/// The largest entry file read back (`spec/limits.md`).
const ENTRY: Limit = crate::limits::DIAGNOSTICS_ENTRY;

/// How serious an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Level {
    Error,
    Warning,
    Info,
}

/// One diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) at: SystemTime,
    pub(crate) level: Level,
    pub(crate) message: String,
    pub(crate) source: Option<String>,
    pub(crate) line: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    at: u64,
    level: Level,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
}

/// The diagnostics store of this machine.
pub(crate) struct Diagnostics {
    root: Root,
}

impl Diagnostics {
    /// Opens the diagnostics folder at `dir`, creating it. An entry carries
    /// its own time, from the dispatcher's clock.
    pub(crate) fn open(ctx: &Ctx, dir: &Path) -> Result<Diagnostics, FsError> {
        fsroot::create_dir_all(ctx, dir)?;
        Ok(Diagnostics {
            root: Root::open(ctx, SourceId::own(OwnRoot::Diagnostics), dir)?,
        })
    }

    /// Records one entry for the app at `app` in the source whose root is
    /// at `root`, then drops the oldest above the cap. Never fails: losing
    /// a diagnostic loses only a hint.
    pub(crate) fn record(&self, ctx: &Ctx, root: &Path, app: &Ref, entry: &Entry) {
        let Ok(folder) = Rel::parse(&key(root, app)) else {
            return;
        };
        let top = match self.root.open_dir(ctx, &Rel::root()) {
            Ok(top) => top,
            Err(_) => return,
        };
        match top.create_dir(ctx, folder.as_str()) {
            Ok(()) | Err(FsError::Exists) => {}
            Err(_) => return,
        }
        let stored = Stored {
            version: 1,
            at: unix_ms(entry.at),
            level: entry.level,
            message: truncate(&entry.message, as_usize::DIAGNOSTIC_MESSAGE_MAX_BYTES),
            source: entry
                .source
                .as_deref()
                .map(|s| truncate(s, SOURCE_MAX_BYTES)),
            line: entry.line,
        };
        let Ok(mut bytes) = serde_json::to_vec(&stored) else {
            return;
        };
        bytes.push(b'\n');
        for _ in 0..8 {
            let name = format!("{:016}-{:016x}.json", stored.at, random_u64());
            let Ok(rel) = folder.join(&name) else {
                return;
            };
            match store::create(ctx, &self.root, &rel, &bytes, None, &|_| true, &NoHistory) {
                Err(store::StoreError::Fs(FsError::Exists)) => continue,
                _ => break,
            }
        }
        self.prune(ctx, &folder);
    }

    /// Drops the oldest entries above `DiagnosticsMaxEntries`, tolerating
    /// files another process removed first.
    fn prune(&self, ctx: &Ctx, folder: &Rel) {
        let Ok(mut names) = self.names(ctx, folder) else {
            return;
        };
        let max = as_usize::DIAGNOSTICS_MAX_ENTRIES;
        if names.len() <= max {
            return;
        }
        names.sort_unstable();
        let Ok(dir) = self.root.open_dir(ctx, folder) else {
            return;
        };
        for name in &names[..names.len() - max] {
            let _ = dir.remove_file(ctx, name);
        }
    }

    fn names(&self, ctx: &Ctx, folder: &Rel) -> Result<Vec<String>, FsError> {
        let listing = self.root.list(ctx, folder, usize::MAX)?;
        Ok(listing
            .entries
            .into_iter()
            .filter(|e| e.kind == EntryKind::File && !e.symlink)
            .map(|e| e.name)
            .collect())
    }

    /// The app's entries, newest first, at most `limit`.
    pub(crate) fn list(
        &self,
        ctx: &Ctx,
        root: &Path,
        app: &Ref,
        limit: usize,
    ) -> Result<Vec<Entry>, FsError> {
        let folder = Rel::parse(&key(root, app)).map_err(|_| FsError::InvalidName)?;
        let mut names = match self.names(ctx, &folder) {
            Ok(names) => names,
            Err(FsError::NotFound) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        names.sort_unstable_by(|a, b| b.cmp(a));
        let mut entries = Vec::new();
        for name in names {
            if entries.len() == limit {
                break;
            }
            let Ok(rel) = folder.join(&name) else {
                continue;
            };
            let Ok(read) = store::read(ctx, &self.root, &rel, ENTRY, &|_| true) else {
                continue;
            };
            let Ok(stored) = serde_json::from_slice::<Stored>(&read.bytes) else {
                continue;
            };
            entries.push(Entry {
                at: from_unix_ms(stored.at),
                level: stored.level,
                message: stored.message,
                source: stored.source,
                line: stored.line,
            });
        }
        Ok(entries)
    }
}

/// The folder of one app's log: a digest of its source root and its Ref.
fn key(root: &Path, app: &Ref) -> String {
    let mut hasher = Sha256::new();
    hasher.update(root.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(app.to_string().as_bytes());
    Revision::from_digest(&hasher.finalize()).hex().to_owned()
}

/// `text` cut to at most `max` bytes on a character boundary.
fn truncate(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests;
