//! What tells that an entry of a folder changed, for the watchers that
//! judge a change by what the folder holds rather than by what the system
//! says of it: the kqueue on iOS, which says only that a folder's entries
//! changed, never which, and FSEvents on macOS, whose flags carry a file's
//! earlier changes into a later one (`spec/events.md` §1).

use crate::refs::Rel;
use cap_std::fs::{Dir, Metadata, MetadataExt};
use std::collections::BTreeMap;
use std::io;

/// At most this many entries of a folder are remembered: what a folder
/// holds past them is not known.
pub(super) const ENTRIES_MAX: usize = 4096;

/// What tells that an entry changed: whether it is a file, its identity,
/// and, unless it is a folder, its size and date, and whether its bytes
/// are on this device. A folder's date moves with what is inside it,
/// which a watch of the folder above does not cover. Its mode, its owner,
/// its extended attributes, and when it was last read are not part of it:
/// a reader sees none of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) file: bool,
    pub(super) dev: u64,
    pub(super) ino: u64,
    pub(super) size: u64,
    pub(super) modified: (i64, i64),
    /// Whether its bytes are here: a file whose content the system keeps
    /// elsewhere until it is read (an iCloud Drive placeholder, which the
    /// core refuses to read as `not_downloaded`) holds no blocks.
    pub(super) local: bool,
}

impl Stamp {
    pub(super) fn of(meta: &Metadata) -> Stamp {
        let folder = meta.is_dir();
        Stamp {
            file: meta.is_file(),
            dev: meta.dev(),
            ino: meta.ino(),
            size: if folder { 0 } else { meta.len() },
            modified: if folder {
                (0, 0)
            } else {
                (meta.mtime(), meta.mtime_nsec())
            },
            local: !meta.is_file() || meta.blocks() > 0 || meta.len() == 0,
        }
    }
}

/// What the folder `dir` at `rel` holds that a Ref can name, by name, at
/// most `max`, and whether it holds more. Hidden entries — the
/// core's staging names among them — cannot be named, and an entry gone
/// before it was looked at is passed over.
pub(super) fn entries(
    dir: &Dir,
    rel: &Rel,
    max: usize,
) -> io::Result<(BTreeMap<String, Stamp>, bool)> {
    let mut entries = BTreeMap::new();
    for entry in dir.entries()? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| rel.join(name).is_ok()) else {
            continue;
        };
        if entries.len() == max {
            return Ok((entries, true));
        }
        if let Ok(meta) = dir.symlink_metadata(name) {
            entries.insert(name.to_owned(), Stamp::of(&meta));
        }
    }
    Ok((entries, false))
}
