//! The copy of an agent's folder the companion keeps and runs (decision 51):
//! taken at `enable`, from the bytes the digest is taken of, in the
//! companion's own folder, at `copies/<the enabling's id>/<the folder's
//! name>`, so a run's `${PWD##*/}` is the agent's name. A run executes it,
//! never the workspace's files. Its `state`, `runs`, and `arti.json` are
//! links to the agent's own, which stay in the workspace. Beside it, a
//! run holds `.held` from its start to its end, and a copy is removed only
//! when nothing holds it.
//!
//! A copy is made and checked through folders held open, from the
//! companion's own folder down (`artidir-fs`'s `folder`): no link in the
//! copy, or on the way to it from there, is followed. Its hold, a sweep,
//! and a removal take the companion's own folder by its path: it is the
//! user's, outside every workspace.

use crate::digest::{self, LINKED, Refusal, Tree};
use crate::list::Entry;
use artidir_fs::folder::{Folder, Kind};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The copies' folder in the companion's own.
pub const COPIES: &str = "copies";

/// The file beside a copy that each run of it holds.
pub const HELD: &str = ".held";

/// Whether `id` can name a copy: lowercase hex, as `enable` makes one.
fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Where the copy of `entry` is kept; none for an entry whose id could
/// name no copy.
pub fn path(home: &Path, entry: &Entry) -> Option<PathBuf> {
    let name = entry.folder.file_name()?;
    is_id(&entry.id).then(|| home.join(COPIES).join(&entry.id).join(name))
}

/// Makes the copy of the agent's folder held at `folder`, enabled at the
/// path `own`, for the enabling `id`, and returns the digest taken of the
/// same bytes. What was made is removed when it fails.
pub fn make(home: &Path, id: &str, folder: &Folder, own: &Path) -> Result<Tree, Refusal> {
    let unwritable = |e: io::Error| Refusal::Unwritable(e.to_string());
    let name = own
        .file_name()
        .ok_or_else(|| Refusal::Unwritable("the folder has no name".to_owned()))?;
    if !is_id(id) {
        return Err(Refusal::Unwritable(format!("{id} names no copy")));
    }
    let own_folder = Folder::open(home).map_err(unwritable)?;
    let copies = OsStr::new(COPIES);
    match own_folder.stat(copies) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            own_folder
                .create_folder(copies, 0o700)
                .map_err(unwritable)?;
        }
        Ok(stat) if stat.kind == Kind::Folder => {}
        Ok(_) => {
            return Err(Refusal::Unwritable(format!(
                "{COPIES} in its own folder is not a folder"
            )));
        }
        Err(e) => return Err(unwritable(e)),
    }
    let root = own_folder.folder(copies).map_err(unwritable)?;
    root.create_folder(OsStr::new(id), 0o700)
        .map_err(unwritable)?;
    let made = root
        .folder(OsStr::new(id))
        .and_then(|at| {
            at.create_folder(name, 0o700)?;
            at.folder(name)
        })
        .map_err(unwritable)
        .and_then(|to| digest::copy(folder, &to, own));
    if made.is_err() {
        remove(home, id);
    }
    made
}

/// Removes the copy of the enabling `id`, never through a link.
pub fn remove(home: &Path, id: &str) {
    if is_id(id) {
        let at = home.join(COPIES).join(id);
        if std::fs::remove_dir_all(&at).is_err() {
            let _ = std::fs::remove_file(&at);
        }
    }
}

/// What a run of the copy at `copy` is given as its standard input: the
/// copy's `.held`, empty, locked shared. The lock lasts while any process
/// of the run keeps it open, though the service that started the run
/// ends, and it reads as nothing.
pub fn hold(copy: &Path) -> std::io::Result<File> {
    let at = copy
        .parent()
        .ok_or_else(|| std::io::Error::other("the copy has no folder"))?
        .join(HELD);
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&at)?;
    let held = File::open(&at)?;
    held.lock_shared()?;
    Ok(held)
}

/// Whether a run holds the copy of the enabling `id`: what the hold says
/// is so while the run goes, whatever service started it and whether it
/// still serves. A hold that cannot be read holds nothing.
pub fn running(home: &Path, id: &str) -> bool {
    if !is_id(id) {
        return false;
    }
    match File::open(home.join(COPIES).join(id).join(HELD)) {
        Ok(file) => matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

/// Removes every copy that no id in `keep` names, and that no run holds.
/// Only a name a copy could have is touched, in a copies' folder that is
/// a folder, and nothing is removed through a link.
pub fn sweep(home: &Path, keep: &BTreeSet<String>) {
    let root = home.join(COPIES);
    if !std::fs::symlink_metadata(&root).is_ok_and(|m| m.file_type().is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        if let Some(id) = entry.file_name().to_str()
            && is_id(id)
            && !keep.contains(id)
        {
            // Taken while it is removed, so it is removed only as no run
            // holds it; when it cannot be read, the copy stays.
            let held = match File::open(root.join(id).join(HELD)) {
                Ok(file) => match file.try_lock() {
                    Ok(()) => Some(file),
                    Err(_) => continue,
                },
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    None
                }
                Err(_) => continue,
            };
            remove(home, id);
            drop(held);
        }
    }
}

/// Why a copy is not as it was made: what it says, and a key that names
/// this change, so one change is recorded once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAsMade {
    pub words: String,
    pub key: String,
}

/// The copy of `entry`, when it is as it was made: the same files with
/// the same bytes as the digest `enable` took, and its links as made.
pub fn check(home: &Path, entry: &Entry) -> Result<PathBuf, NotAsMade> {
    let none = || NotAsMade {
        words: "artidir-run keeps no copy of it".to_owned(),
        key: "copy:none".to_owned(),
    };
    let not_a_folder = || NotAsMade {
        words: "its copy is not a folder".to_owned(),
        key: "copy:not a folder".to_owned(),
    };
    let copy = path(home, entry).ok_or_else(none)?;
    let name = copy.file_name().ok_or_else(none)?;
    // From the companion's own folder down, each folder opened from the
    // one above: a link on the way is no copy.
    let at = Folder::open(home)
        .and_then(|home| home.folder(OsStr::new(COPIES)))
        .and_then(|copies| copies.folder(OsStr::new(&entry.id)))
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => none(),
            _ => not_a_folder(),
        })?;
    let held = match at.stat(name) {
        Ok(stat) if stat.kind == Kind::Folder => at.folder(name).map_err(|_| not_a_folder())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(none()),
        _ => return Err(not_a_folder()),
    };
    match digest::take_copy(&held, &entry.folder) {
        Ok(tree) if tree.digest == entry.digest => Ok(copy),
        Ok(tree) => Err(NotAsMade {
            words: digest::changes(&entry.files, &tree.files).join(", "),
            key: format!("copy:{}", tree.digest),
        }),
        Err(refusal) => Err(NotAsMade {
            words: refusal.words(),
            key: format!("copy:{}", refusal.key()),
        }),
    }
}

/// Why the agent's own `state/` or `runs/` cannot be run with.
pub enum Unmade {
    /// It is a link, or not a folder: a change since it was enabled.
    Changed(String),
    /// It could not be made: the system's words.
    Cannot(String),
}

/// Makes the agent's own `state/` and `runs/` in the agent's folder held
/// at `folder` when they are not there, as its run would, so the copy's
/// links lead to a folder; one that is a link or not a folder is refused.
pub fn own_folders(folder: &Folder) -> Result<(), Unmade> {
    for name in LINKED.iter().filter(|n| **n != "arti.json") {
        let entry = OsStr::new(name);
        match folder.stat(entry) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                folder
                    .create_folder(entry, 0o777)
                    .map_err(|e| Unmade::Cannot(format!("its {name}/ could not be made: {e}")))?;
            }
            Ok(stat) if stat.kind == Kind::Folder => {}
            Ok(_) => {
                return Err(Unmade::Changed(format!(
                    "{name} is not a folder: a link, or a file"
                )));
            }
            Err(e) => {
                return Err(Unmade::Cannot(format!(
                    "its {name}/ could not be read: {e}"
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_enable_makes_names_a_copy() {
        for id in ["0123456789abcdef", "e1"] {
            assert!(is_id(id), "{id}");
        }
        for id in ["", "..", "../x", "ABC", "a/b", ".tmp", &"a".repeat(65)] {
            assert!(!is_id(id), "{id}");
        }
    }
}
