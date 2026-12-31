//! The companion's list: each agent the user enabled, in the companion's
//! own folder on this machine (`run/README.md`). Only the commands write
//! it, each under the list's lock; the service reads it, under the same
//! lock shared, before it starts anything. A list that cannot be read
//! starts nothing and is never written over.

use crate::place::{Unwatched, Watch, Why};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The list's file in the companion's folder.
pub const LIST: &str = "agents.json";
/// The lock the commands hold to change the list, and the service, shared,
/// while it starts what the list holds.
pub const LOCK: &str = "agents.lock";
/// The version of the list's shape.
const VERSION: u64 = 1;

/// One agent the user enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// This enabling's own id: a new one each time the agent is enabled.
    pub id: String,
    /// The agent's folder: its real path when it was enabled.
    pub folder: PathBuf,
    /// The folder's Ref, as `artidir` named it.
    pub reference: String,
    /// `--every`, as written, with its minutes.
    pub every: Option<(String, u32)>,
    /// The gap after a start before a change starts another, in seconds.
    pub gap: u64,
    /// When it was enabled, in seconds since the epoch.
    pub enabled: i64,
    /// The digest of the folder (decision 51), and each file's.
    pub digest: String,
    pub files: BTreeMap<String, String>,
    /// The card's fills when it was enabled, as one JSON text.
    pub fills: String,
    /// The outboxes it watches, and those it does not.
    pub watches: Vec<Watch>,
    pub unwatched: Vec<Unwatched>,
    /// What followed the templates' runner, kept for `disable`.
    pub tail: String,
    /// The last `start` the user asked for: a new id each time.
    pub ask: Option<String>,
    /// Whether it runs its folder as it is now, `--follow`, rather than
    /// as it was when it was enabled.
    pub follow: bool,
}

/// Why the list could not be read: it starts nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable(pub String);

impl Entry {
    /// The folder's name, as the user names the agent.
    pub fn name(&self) -> String {
        self.folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "folder": self.folder.to_string_lossy(),
            "ref": self.reference,
            "every": self.every.as_ref().map(|(text, _)| text.clone()),
            "gapSeconds": self.gap,
            "enabled": self.enabled,
            "digest": self.digest,
            "files": self.files,
            "fills": self.fills,
            "watches": self.watches.iter().map(|w| json!({
                "ref": w.reference, "real": w.real.to_string_lossy() })).collect::<Vec<_>>(),
            "unwatched": self.unwatched.iter().map(|u| json!({
                "ref": u.reference, "why": u.why.code(),
                "reason": match &u.why { Why::Unreadable(r) => Some(r.clone()), _ => None } }))
                .collect::<Vec<_>>(),
            "tail": self.tail,
            "ask": self.ask,
            "follow": self.follow,
        })
    }

    /// An entry as the list holds it; none when any part is missing or is
    /// not its shape, so an entry that is not whole never starts.
    fn from_json(value: &Value) -> Option<Entry> {
        let text = |key: &str| value[key].as_str().map(str::to_owned);
        let every = match &value["every"] {
            Value::Null => None,
            Value::String(text) => Some((text.clone(), artidir_base::duration::minutes(text)?)),
            _ => return None,
        };
        let files = value["files"]
            .as_object()?
            .iter()
            .map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let watches = value["watches"]
            .as_array()?
            .iter()
            .map(|w| {
                Some(Watch {
                    reference: w["ref"].as_str()?.to_owned(),
                    real: PathBuf::from(w["real"].as_str()?),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let unwatched = value["unwatched"]
            .as_array()?
            .iter()
            .map(|u| {
                let why = match u["why"].as_str()? {
                    "another_source" => Why::AnotherSource,
                    "not_its_place" => Why::NotItsPlace,
                    "unreadable" => Why::Unreadable(u["reason"].as_str()?.to_owned()),
                    _ => return None,
                };
                Some(Unwatched {
                    reference: u["ref"].as_str()?.to_owned(),
                    why,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let digest = text("digest").filter(|d| d.starts_with("sha256:") && d.len() == 71)?;
        let folder = PathBuf::from(text("folder")?);
        if !folder.is_absolute() {
            return None;
        }
        let ask = match &value["ask"] {
            Value::Null => None,
            Value::String(ask) => Some(ask.clone()),
            _ => return None,
        };
        // Absent in a list written before an agent could follow its folder.
        let follow = match &value["follow"] {
            Value::Null => false,
            Value::Bool(follow) => *follow,
            _ => return None,
        };
        Some(Entry {
            id: text("id").filter(|id| !id.is_empty())?,
            folder,
            reference: text("ref")?,
            every,
            gap: value["gapSeconds"].as_u64()?,
            enabled: value["enabled"].as_i64()?,
            digest,
            files,
            fills: text("fills")?,
            watches,
            unwatched,
            tail: text("tail")?,
            ask,
            follow,
        })
    }
}

/// The list as read: each entry, or none for an entry that is not whole,
/// with the folder it names when it names one.
#[derive(Debug, Clone, Default)]
pub struct List {
    pub entries: Vec<Result<Entry, Option<PathBuf>>>,
}

impl List {
    /// The whole entries.
    pub fn agents(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter_map(|e| e.as_ref().ok())
    }
}

/// Reads the list in the companion's folder `home`: empty when there is
/// none yet.
pub fn read(home: &Path) -> Result<List, Unreadable> {
    let path = home.join(LIST);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(List::default()),
        Err(e) => return Err(Unreadable(format!("the list could not be read: {e}"))),
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| Unreadable("the list is not JSON".to_owned()))?;
    if value["version"].as_u64() != Some(VERSION) {
        return Err(Unreadable("the list is of another version".to_owned()));
    }
    let entries = value["agents"]
        .as_array()
        .ok_or(Unreadable("the list holds no agents".to_owned()))?
        .iter()
        .map(|v| Entry::from_json(v).ok_or_else(|| v["folder"].as_str().map(PathBuf::from)))
        .collect();
    Ok(List { entries })
}

/// Writes `list` in place of the one in `home`: a new file renamed over
/// it, so the service never reads half of one.
pub fn write(home: &Path, list: &[Entry]) -> std::io::Result<()> {
    let value = json!({
        "version": VERSION,
        "agents": list.iter().map(Entry::to_json).collect::<Vec<_>>(),
    });
    let text = serde_json::to_string_pretty(&value).map_err(std::io::Error::other)? + "\n";
    replace_file(&home.join(LIST), text.as_bytes())
}

/// Writes `bytes` to `path` through a new file beside it, renamed over it.
pub fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// The list's lock, opened.
pub fn lock_file(home: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(LOCK))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry {
            id: "e1".into(),
            folder: PathBuf::from("/ws/agents/desk"),
            reference: "main:agents/desk".into(),
            every: Some(("PT1H".into(), 60)),
            gap: 10,
            enabled: 1_797_675_300,
            digest: format!("sha256:{}", "0".repeat(64)),
            files: BTreeMap::from([("run/run.sh".into(), "ab".into())]),
            fills: "[\"main:apps/desk/data/receipts.json\"]".into(),
            watches: vec![Watch {
                reference: "main:apps/desk/data/outbox".into(),
                real: PathBuf::from("/ws/apps/desk/data/outbox"),
            }],
            unwatched: vec![Unwatched {
                reference: "books:apps/b/data/outbox".into(),
                why: Why::AnotherSource,
            }],
            tail: ", claude -p".into(),
            ask: Some("k1".into()),
            follow: true,
        }
    }

    #[test]
    fn an_entry_reads_back_as_it_was_written() {
        let e = entry();
        assert_eq!(Entry::from_json(&e.to_json()), Some(e));
    }

    #[test]
    fn an_entry_that_is_not_whole_never_starts() {
        for missing in ["id", "digest", "files", "folder", "gapSeconds", "watches"] {
            let mut value = entry().to_json();
            value.as_object_mut().unwrap().remove(missing);
            assert_eq!(Entry::from_json(&value), None, "{missing}");
        }
        let mut value = entry().to_json();
        value["digest"] = json!("sha256:short");
        assert_eq!(Entry::from_json(&value), None);
        value = entry().to_json();
        value["every"] = json!("PT30S");
        assert_eq!(Entry::from_json(&value), None);
    }

    #[test]
    fn an_entry_follows_its_folder_only_where_it_says_so() {
        let mut value = entry().to_json();
        value.as_object_mut().unwrap().remove("follow");
        assert!(!Entry::from_json(&value).unwrap().follow);
        value["follow"] = json!("yes");
        assert_eq!(Entry::from_json(&value), None);
    }
}
