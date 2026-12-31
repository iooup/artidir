//! Where an agent's outboxes are on disk (`run/README.md`). The companion
//! places one only in the agent's own source: `artidir get --json` names
//! the Ref of the card it is given by path, which gives the source's root,
//! and it asks again for the Ref of the place it derived before it
//! watches it. An outbox in another source, or one whose place is not
//! where its Ref says, is not watched, and `status` says why.

use crate::artidir::{Artidir, Got};
use artidir_base::refs::{Ref, Rel, SourceId};
use artidir_fs::folder::Folder;
use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// An outbox the companion watches: its Ref, and the folder's real path,
/// fixed at `enable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub reference: String,
    pub real: PathBuf,
}

/// An outbox the companion does not watch: its Ref, or the fill's when
/// the outbox could not be named, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwatched {
    pub reference: String,
    pub why: Why,
}

/// Why an outbox is not watched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// It is in a source other than the agent's own.
    AnotherSource,
    /// Its place on disk is not where its Ref says: a link on the way, or
    /// an answer of `artidir` that did not name it.
    NotItsPlace,
    /// Its app's manifest could not be read: artidir's reason.
    Unreadable(String),
}

impl Why {
    pub fn code(&self) -> &'static str {
        match self {
            Why::AnotherSource => "another_source",
            Why::NotItsPlace => "not_its_place",
            Why::Unreadable(_) => "unreadable",
        }
    }

    pub fn words(&self) -> String {
        match self {
            Why::AnotherSource => "it is in another source, which this program cannot place on disk; the agent runs at its rhythm and when started".to_owned(),
            Why::NotItsPlace => "its folder on disk is not where its Ref says, as through a link".to_owned(),
            Why::Unreadable(reason) => format!("its app's arti.json could not be read: {reason}"),
        }
    }
}

/// The agent's own source: its id, its root on disk, and the agent
/// folder's Ref.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: SourceId,
    pub root: PathBuf,
    pub agent: Ref,
}

/// The agent's source, from the Ref `artidir get --json` names for its
/// card, given by its real path.
pub fn source_of(artidir: &Artidir, folder: &Path) -> Result<Source, String> {
    let card = folder.join("arti.json");
    let reference = match artidir.get(card.as_os_str())? {
        Got::File { reference, .. } => reference,
        Got::Refused { reason, .. } => {
            return Err(format!(
                "artidir could not read its arti.json ({reason}): an agent's folder is in a source artidir knows, such as the workspace"
            ));
        }
    };
    source_at(&reference, folder)
}

/// The source of the agent at `folder`, whose card `artidir` names
/// `reference`: the folder above it by each segment of the Ref, which must
/// be the folder's own names.
fn source_at(reference: &str, folder: &Path) -> Result<Source, String> {
    let card = Ref::parse(reference).map_err(|_| "artidir named no Ref of its arti.json")?;
    let agent = match (card.rel().name(), card.rel().parent()) {
        (Some("arti.json"), Some(agent)) => agent,
        _ => return Err(format!("artidir named {reference} for its arti.json")),
    };
    let mut root = folder.to_path_buf();
    for segment in agent.segments().collect::<Vec<_>>().into_iter().rev() {
        if root.file_name().map(|n| n.to_string_lossy() == segment) != Some(true) {
            return Err(format!(
                "artidir named {reference}, which is not where the folder is"
            ));
        }
        root.pop();
    }
    Ok(Source {
        id: card.source().clone(),
        root,
        agent: Ref::new(card.source().clone(), agent),
    })
}

/// What the agent's fills give: the outboxes watched, and those not.
pub fn outboxes(artidir: &Artidir, source: &Source, fills: &[Ref]) -> (Vec<Watch>, Vec<Unwatched>) {
    let mut watches = Vec::new();
    let mut unwatched = Vec::new();
    for fill in fills {
        let outbox = match outbox_of(artidir, fill) {
            Ok(Some(outbox)) => outbox,
            Ok(None) => continue,
            Err(why) => {
                unwatched.push(Unwatched {
                    reference: fill.to_string(),
                    why,
                });
                continue;
            }
        };
        let place = if outbox.source() != &source.id {
            Err(Why::AnotherSource)
        } else {
            placed(artidir, &source.root, &outbox)
        };
        let reference = outbox.to_string();
        match place {
            Ok(real) => {
                if !watches.iter().any(|w: &Watch| w.reference == reference) {
                    watches.push(Watch { reference, real });
                }
            }
            Err(why) => {
                if !unwatched.iter().any(|u| u.reference == reference) {
                    unwatched.push(Unwatched { reference, why });
                }
            }
        }
    }
    (watches, unwatched)
}

/// The Ref of the outbox folder whose receipts `fill` names: the fill is
/// `<app>/data/<receipts>`, and the app's manifest names that receipts
/// beside its outbox folder. None when the fill is not such a file.
fn outbox_of(artidir: &Artidir, fill: &Ref) -> Result<Option<Ref>, Why> {
    let segments: Vec<&str> = fill.rel().segments().collect();
    // The innermost app first: each `data` segment with something after it.
    for at in (1..segments.len().saturating_sub(1)).rev() {
        if segments[at] != "data" {
            continue;
        }
        let app = segments[..at].join("/");
        let receipts = segments[at + 1..].join("/");
        let id = fill.source();
        let manifest = OsString::from(format!("{id}:{app}/arti.json"));
        let content = match artidir.get(&manifest) {
            Ok(Got::File {
                content: Some(content),
                ..
            }) => content,
            // A manifest that is there and cannot be read is named, never
            // taken for an app with no outbox.
            Ok(Got::File { content: None, .. }) => {
                return Err(Why::Unreadable("it is not UTF-8".to_owned()));
            }
            Ok(Got::Refused { reason, .. }) if reason == "not_found" => continue,
            Ok(Got::Refused { reason, .. }) => return Err(Why::Unreadable(reason)),
            Err(e) => return Err(Why::Unreadable(e)),
        };
        let Ok(manifest) = serde_json::from_str::<Value>(&content) else {
            return Err(Why::Unreadable("it is not JSON".to_owned()));
        };
        let outbox = &manifest["outbox"];
        if outbox["receipts"].as_str() != Some(receipts.as_str()) {
            continue;
        }
        let Some(folder) = outbox["folder"].as_str() else {
            continue;
        };
        // A folder that is not a portable relative path below `data/`, as
        // a Ref holds one, is never joined to a place on disk.
        let place = Rel::parse(&format!("{app}/data"))
            .and_then(|data| Ok((data, Rel::parse(folder)?)))
            .ok()
            .filter(|(_, folder)| !folder.is_root())
            .and_then(|(data, folder)| data.join_rel(&folder).ok());
        return match place {
            Some(rel) => Ok(Some(Ref::new(id.clone(), rel))),
            None => Err(Why::NotItsPlace),
        };
    }
    Ok(None)
}

/// The name asked for inside an outbox folder to learn the folder's Ref:
/// no outbox file has it, since each ends in `.json`.
const PROBE: &str = "artidir-run-probe";

/// The real path of the outbox below `root`, the root of its source, once
/// `artidir` names its Ref as `outbox`: for a folder that is there, the Ref
/// of a name in it that is not; for one that is not there yet, its own.
fn placed(artidir: &Artidir, root: &Path, outbox: &Ref) -> Result<PathBuf, Why> {
    let path = root.join(outbox.rel().as_str());
    let outbox = outbox.to_string();
    let (asked, expected) = match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_dir() => {
            let probe = (0..8)
                .map(|n| {
                    if n == 0 {
                        PROBE.to_owned()
                    } else {
                        format!("{PROBE}-{n}")
                    }
                })
                .find(|name| {
                    matches!(
                        std::fs::symlink_metadata(path.join(name)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound
                    )
                })
                .ok_or(Why::NotItsPlace)?;
            (path.join(&probe), format!("{outbox}/{probe}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (path.clone(), outbox.clone()),
        _ => return Err(Why::NotItsPlace),
    };
    match artidir.get(asked.as_os_str()) {
        Ok(Got::Refused { reason, reference })
            if reason == "not_found" && reference.as_deref() == Some(expected.as_str()) => {}
        _ => return Err(Why::NotItsPlace),
    }
    // The place `artidir` named, still: a link put there since leads
    // elsewhere.
    match real_path(&path) {
        Some(real) if real == path => Ok(real),
        _ => Err(Why::NotItsPlace),
    }
}

/// What `status` and a refusal say of an agent's folder that a link now
/// leads to, at or above it.
pub const MOVED: &str = "a link now leads to its folder, which is not where it was enabled";

/// Why an agent's folder was not opened at its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Away {
    /// Nothing is at its path.
    Gone,
    /// A link now leads to it, at it or above it: [`MOVED`].
    Moved,
    /// What is at its place is not a folder.
    NotAFolder,
    /// It could not be opened: the system's words.
    Unreadable(String),
}

/// Opens the agent's folder at `folder`, the real path it had when it was
/// enabled, when that is still where it is: the path the system keeps
/// for what was opened is `folder`, so no link led there, at it or above
/// it. The companion reads, starts, records, and writes a card only
/// through the folder this holds, never by its path again, so a link put
/// in after it was opened leads nothing (`run/README.md`).
pub fn open(folder: &Path) -> Result<Folder, Away> {
    match Folder::open(folder) {
        Ok(held) => match held.real_path() {
            Ok(real) if real == folder => Ok(held),
            Ok(_) => Err(Away::Moved),
            Err(e) => Err(Away::Unreadable(e.to_string())),
        },
        // What is there, only to say why: nothing is opened by it.
        Err(e) => match std::fs::symlink_metadata(folder) {
            Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => Err(Away::Gone),
            Ok(meta) if meta.file_type().is_symlink() => Err(Away::Moved),
            Ok(_) if real_path(folder).as_deref() != Some(folder) => Err(Away::Moved),
            Ok(meta) if !meta.file_type().is_dir() => Err(Away::NotAFolder),
            _ => Err(Away::Unreadable(e.to_string())),
        },
    }
}

/// The real path of `path`: of the folder when it is there, else of the
/// folder that would hold it, joined with its name.
pub fn real_path(path: &Path) -> Option<PathBuf> {
    match std::fs::canonicalize(path) {
        Ok(real) => Some(real),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = std::fs::canonicalize(path.parent()?).ok()?;
            Some(parent.join(path.file_name()?))
        }
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{card, kept, record};

    /// A test's folder, removed when it is dropped, however its test ends.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const CARD: &str = "{\"agent\": {\"runner\": \"by hand: sh run/run.sh\"}}\n";

    /// The folder at `at` moved aside to `aside`, and a link to `to` put in
    /// its place.
    fn swap_for_link(at: &Path, aside: &Path, to: &Path) {
        std::fs::rename(at, aside).unwrap();
        std::os::unix::fs::symlink(to, at).unwrap();
    }

    /// What is in `folder`, sorted.
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Opens the agent's folder at its place, puts a link in `at`'s place
    /// to `to`, and then reads and writes through what it opened: the
    /// card replaced, `state/` and `runs/` made, a record written. Each
    /// lands in the folder opened, now at `written`, and nothing where
    /// the link leads; the path is no longer the folder's place.
    fn through_the_open_folder(agent: &Path, at: &Path, to: &Path, written: &Path) {
        let held = open(agent).unwrap();
        swap_for_link(at, &at.with_extension("aside"), to);
        assert!(matches!(open(agent), Err(Away::Moved)));
        card::replace(&held, |c| Ok(c.text.replace("by hand", "changed"))).unwrap();
        assert!(kept::own_folders(&held).is_ok());
        let record = record::write_failed(&held, 0, "not started").unwrap();
        assert_eq!(names(written), ["arti.json", "run", "runs", "state"]);
        assert_eq!(names(&written.join("runs")), [record]);
        assert!(
            std::fs::read_to_string(written.join("arti.json"))
                .unwrap()
                .contains("changed")
        );
        assert_eq!(names(to), ["desk"], "nothing where the link leads");
        assert_eq!(names(&to.join("desk")), ["arti.json"]);
        assert_eq!(
            std::fs::read_to_string(to.join("desk/arti.json")).unwrap(),
            "theirs"
        );
    }

    fn lab(name: &str) -> (Scratch, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("artidir-run-place-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("w/agents/desk/run")).unwrap();
        std::fs::write(dir.join("w/agents/desk/arti.json"), CARD).unwrap();
        std::fs::write(dir.join("w/agents/desk/run/run.sh"), "true\n").unwrap();
        std::fs::create_dir_all(dir.join("other/desk")).unwrap();
        std::fs::write(dir.join("other/desk/arti.json"), "theirs").unwrap();
        let real = std::fs::canonicalize(&dir).unwrap();
        (Scratch(dir), real)
    }

    #[test]
    fn a_link_put_in_at_the_folder_after_it_was_opened_leads_no_write() {
        let (_lab, dir) = lab("at");
        let agent = dir.join("w/agents/desk");
        let other = dir.join("other");
        // The agent's folder itself becomes a link to another agent's.
        through_the_open_folder(&agent, &agent, &other, &dir.join("w/agents/desk.aside"));
    }

    #[test]
    fn a_link_put_in_above_the_folder_after_it_was_opened_leads_no_write() {
        let (_lab, dir) = lab("above");
        let agent = dir.join("w/agents/desk");
        let agents = dir.join("w/agents");
        through_the_open_folder(
            &agent,
            &agents,
            &dir.join("other"),
            &dir.join("w/agents.aside/desk"),
        );
    }

    #[test]
    fn the_source_is_the_folder_above_the_agent_by_its_ref() {
        let folder = Path::new("/w/agents/desk");
        let source = source_at("main:agents/desk/arti.json", folder).unwrap();
        assert_eq!(source.root, Path::new("/w"));
        assert_eq!(source.agent.to_string(), "main:agents/desk");
        // An agent at a source's root is named as artidir names a root.
        let at_root = source_at("main:arti.json", folder).unwrap();
        assert_eq!(at_root.root, folder);
        assert_eq!(at_root.agent.to_string(), "main:.");
        for wrong in [
            "main:agents/other/arti.json",
            "main:agents/desk/card.json",
            "main:",
            "agents/desk/arti.json",
            "main:agents/.desk/arti.json",
        ] {
            assert!(source_at(wrong, folder).is_err(), "{wrong}");
        }
    }
}
