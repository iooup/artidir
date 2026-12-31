//! A page's web storage as files (decision 55, `spec/format.md` §3.7): the
//! storage layer the core places after the client into an entry that names
//! `localStorage` or `sessionStorage` (`spec/rendering.md` §2 item 4), and
//! the values it is composed with, read from the app's `data/storage/` under
//! the reader's grants. The layer decodes each file's name into its key;
//! the core passes names, so the two never disagree on one.

use crate::ctx::Ctx;
use crate::fsroot::{EntryKind, FsError, Root};
use crate::limits::{SEGMENT_MAX_BYTES, STORAGE_MAX_BYTES, STORAGE_MAX_KEYS, as_usize};
use crate::manifest::DATA;
use crate::refs::{Ref, Rel};
use crate::store::{self, StoreError};
use regex::Regex;
use serde::Serialize;
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

/// The storage layer, `kit/src/storage.js` as the hosts inject it: a
/// function expression the core calls with what it composed.
const LAYER: &str = include_str!("../../../kit/dist/artidir-storage.js");

/// The folder of an app's `data/` that holds its page's keys.
pub(crate) const STORAGE: &str = "storage";

/// Whether an entry names `localStorage` or `sessionStorage`, and so gets the
/// layer: a textual test, as `check`'s scan is, so a name in a comment
/// counts too.
pub(crate) fn uses_storage(html: &str) -> bool {
    static NAMES: OnceLock<Option<Regex>> = OnceLock::new();
    NAMES
        .get_or_init(|| Regex::new(r"\b(?:localStorage|sessionStorage)\b").ok())
        .as_ref()
        .is_some_and(|names| names.is_match(html))
}

/// One key file of `data/storage/`, as the layer receives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StoredFile {
    /// Its rel in the app folder: `data/storage/<name>`.
    pub(crate) file: String,
    /// Its exact text.
    pub(crate) text: String,
    pub(crate) revision: String,
    /// When it was last modified, in milliseconds since the epoch, which
    /// decides between a key's two files; 0 when the system gives none.
    pub(crate) modified: u64,
}

/// What a page's store is composed with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stored {
    pub(crate) files: Vec<StoredFile>,
    /// Whether the reader could read the folder: a store that could not
    /// keeps the page's values in memory and saves nothing.
    pub(crate) read: bool,
    /// Whether the guest is a lone page, which has no `data/`.
    pub(crate) page: bool,
    /// Whether the folder held more than the store's bound.
    pub(crate) truncated: bool,
}

impl Stored {
    /// The store of a lone page: nothing to read, nothing saved.
    pub(crate) fn page() -> Stored {
        Stored {
            files: Vec::new(),
            read: false,
            page: true,
            truncated: false,
        }
    }

    fn unread() -> Stored {
        Stored {
            page: false,
            ..Stored::page()
        }
    }
}

/// Reads the key files of the app at `app`, resolved in the source at
/// `root`: the regular files of its `data/storage/`, one level, named
/// `*.json` or `*.txt`, in name order, never through a link, each read only
/// where `may_read` allows its resolved Ref, and only valid UTF-8, until
/// `StorageMaxKeys` files or `max_bytes` of names and text: `StorageMaxBytes`
/// for a guest a window opens, `MCPReadMaxBytes` for a resource an MCP Apps
/// host reads, as much as one read there carries. A folder
/// that is absent is an empty store. One that cannot be listed, that a link
/// takes elsewhere, or that holds a key file the reader may not read gives
/// a store that could not be read: the page is shown nothing, so it saves
/// nothing over what it was not shown. Only a request stopped fails.
pub(crate) fn stored(
    ctx: &Ctx,
    root: &Root,
    app: &Ref,
    may_read: &dyn Fn(&Ref) -> bool,
    max_bytes: u64,
) -> Result<Stored, FsError> {
    let Ok(dir) = app.rel().join(DATA).and_then(|data| data.join(STORAGE)) else {
        return Ok(Stored::unread());
    };
    let listing = match root.list(ctx, &dir, as_usize::SCAN_MAX_ENTRIES) {
        Ok(listing) => listing,
        Err(FsError::NotFound | FsError::NotAFolder) => {
            return Ok(Stored {
                read: true,
                ..Stored::unread()
            });
        }
        Err(FsError::Stopped(stop)) => return Err(FsError::Stopped(stop)),
        Err(_) => return Ok(Stored::unread()),
    };
    if listing.resolved.source() != app.source() || listing.resolved.rel() != &dir {
        return Ok(Stored::unread());
    }
    let mut stored = Stored {
        read: true,
        ..Stored::unread()
    };
    let mut total = 0u64;
    let names = listing.entries.iter().filter(|entry| {
        entry.kind == EntryKind::File
            && !entry.symlink
            && (entry.name.ends_with(".json") || entry.name.ends_with(".txt"))
            && u64::try_from(entry.name.len()).is_ok_and(|len| len <= SEGMENT_MAX_BYTES)
    });
    for entry in names {
        if stored.files.len() >= as_usize::STORAGE_MAX_KEYS {
            stored.truncated = true;
            break;
        }
        let Ok(rel) = dir.join(&entry.name) else {
            continue;
        };
        let stem = u64::try_from(entry.name.len()).unwrap_or(u64::MAX);
        if total.saturating_add(stem).saturating_add(entry.size) > max_bytes {
            stored.truncated = true;
            break;
        }
        let read = match store::read(ctx, root, &rel, crate::limits::READ, &|resolved| {
            resolved == &Ref::new(app.source().clone(), rel.clone()) && may_read(resolved)
        }) {
            Ok(read) => read,
            Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(FsError::Stopped(stop)),
            Err(StoreError::Forbidden | StoreError::Fs(FsError::Forbidden)) => {
                return Ok(Stored::unread());
            }
            Err(_) => continue,
        };
        let size = u64::try_from(read.bytes.len()).unwrap_or(u64::MAX);
        if total.saturating_add(stem).saturating_add(size) > max_bytes {
            stored.truncated = true;
            break;
        }
        let Ok(text) = String::from_utf8(read.bytes) else {
            continue;
        };
        total = total.saturating_add(stem).saturating_add(size);
        let below = Rel::parse(DATA)
            .and_then(|data| data.join(STORAGE))
            .and_then(|storage| storage.join(&entry.name));
        let Ok(below) = below else {
            continue;
        };
        stored.files.push(StoredFile {
            file: below.as_str().to_owned(),
            text,
            revision: read.revision.to_string(),
            modified: entry
                .modified
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .and_then(|since| u64::try_from(since.as_millis()).ok())
                .unwrap_or(0),
        });
    }
    Ok(stored)
}

/// The layer as the classic `<script>` the core places after the client,
/// with what it is composed with written into it. Neither `<` nor a line
/// separator appears raw, so no value can close the element or end a line
/// of the script.
pub(crate) fn script(stored: &Stored) -> String {
    /// The layer's argument, its members in this order whatever a map's
    /// order is, so what a host injects is the same text for the same store.
    #[derive(Serialize)]
    struct Config<'a> {
        files: &'a [StoredFile],
        read: bool,
        page: bool,
        truncated: bool,
        limits: Limits,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Limits {
        storage_max_bytes: u64,
        storage_max_keys: u64,
        segment_max_bytes: u64,
    }
    let config = Config {
        files: &stored.files,
        read: stored.read,
        page: stored.page,
        truncated: stored.truncated,
        limits: Limits {
            storage_max_bytes: STORAGE_MAX_BYTES,
            storage_max_keys: STORAGE_MAX_KEYS,
            segment_max_bytes: SEGMENT_MAX_BYTES,
        },
    };
    let config = serde_json::to_string(&config)
        .unwrap_or_default()
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    format!("<script>{}({config});</script>", LAYER.trim_end())
}
