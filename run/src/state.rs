//! What the service keeps for `status` (`run/README.md`): each agent's last
//! start and last refusal, the change it already recorded, and the last
//! `start` it carried out. Only the service writes it; nothing reads it to
//! decide what runs but the service itself.

use crate::list::Entry;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The service's file in the companion's folder.
pub const STATE: &str = "status.json";
const VERSION: u64 = 1;

/// What started a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Its rhythm, `--every`.
    Rhythm,
    /// A change in an outbox it carries out.
    Outbox,
    /// The user's word, `artidir-run start`.
    Start,
}

impl Cause {
    pub fn code(self) -> &'static str {
        match self {
            Cause::Rhythm => "rhythm",
            Cause::Outbox => "outbox",
            Cause::Start => "start",
        }
    }

    fn of(code: &str) -> Option<Cause> {
        Some(match code {
            "rhythm" => Cause::Rhythm,
            "outbox" => Cause::Outbox,
            "start" => Cause::Start,
            _ => return None,
        })
    }
}

/// Why the service started nothing when a start was due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub at: i64,
    /// `changed`, `unreadable`, `gone`, or `not_started`.
    pub why: String,
    pub note: String,
}

/// A folder that is followed, as the service last took it: the copy that
/// runs in place of the one `enable` made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    /// The copy's id, as an entry's names the copy `enable` made.
    pub id: String,
    pub digest: String,
    pub files: BTreeMap<String, String>,
    pub at: i64,
    /// What had changed since it was taken before.
    pub changes: String,
}

/// A folder that is followed and has changed, as it was first seen so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub digest: String,
    pub at: i64,
}

/// What the service keeps of one agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    /// The entry it belongs to: the list entry's own id.
    pub id: String,
    pub last_start: Option<(i64, Cause)>,
    /// When a start was last tried, started or refused.
    pub last_try: Option<i64>,
    pub last_refusal: Option<Refused>,
    /// The change a failed record was written for, so it is written once.
    pub recorded: Option<String>,
    /// The last `start` it carried out.
    pub ask_done: Option<String>,
    /// Whether a run it started is still going.
    pub running: bool,
    /// Why a due start waits, while it waits.
    pub held: Option<String>,
    /// The outboxes no longer where they were.
    pub moved: Vec<String>,
    /// For an agent that follows its folder: the folder as last taken, and
    /// its change that waits to settle.
    pub taken: Option<Taken>,
    pub settling: Option<Seen>,
}

impl Kept {
    /// `entry` as it runs now: with the copy, the digest, and the files the
    /// service last took of a folder it follows, or as it was enabled.
    pub fn current(&self, entry: &Entry) -> Entry {
        let mut now = entry.clone();
        if let Some(taken) = self.taken_of(entry) {
            now.id = taken.id.clone();
            now.digest = taken.digest.clone();
            now.files = taken.files.clone();
        }
        now
    }

    /// What was last taken of the folder `entry` follows.
    pub fn taken_of(&self, entry: &Entry) -> Option<&Taken> {
        self.taken
            .as_ref()
            .filter(|_| entry.follow && self.id == entry.id)
    }
}

/// What the service keeps, by each agent's folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub agents: BTreeMap<PathBuf, Kept>,
    /// Why the list could not be read, while it cannot.
    pub list: Option<String>,
}

impl State {
    /// The ids of the copies `entries` may run: the one `enable` made of
    /// each, and the one last taken of a folder that is followed.
    pub fn copies<'a>(&self, entries: impl Iterator<Item = &'a Entry>) -> BTreeSet<String> {
        entries
            .flat_map(|entry| {
                let taken = self
                    .agents
                    .get(&entry.folder)
                    .and_then(|kept| kept.taken_of(entry));
                [Some(entry.id.clone()), taken.map(|t| t.id.clone())]
            })
            .flatten()
            .collect()
    }
}

/// The service's file as read: absent, or not readable.
pub enum Read {
    State(State),
    Absent,
    Unreadable,
}

pub fn read(home: &Path) -> Read {
    let bytes = match std::fs::read(home.join(STATE)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Absent,
        Err(_) => return Read::Unreadable,
    };
    match serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(|v| v["version"].as_u64() == Some(VERSION))
        .and_then(|v| from_json(&v))
    {
        Some(state) => Read::State(state),
        None => Read::Unreadable,
    }
}

pub fn write(home: &Path, state: &State) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(&to_json(state)).map_err(std::io::Error::other)? + "\n";
    crate::list::replace_file(&home.join(STATE), text.as_bytes())
}

fn to_json(state: &State) -> Value {
    let agents: serde_json::Map<String, Value> = state
        .agents
        .iter()
        .map(|(folder, k)| {
            (
                folder.to_string_lossy().into_owned(),
                json!({
                    "id": k.id,
                    "lastStart": k.last_start.map(|(at, cause)| json!({ "at": at, "by": cause.code() })),
                    "lastTry": k.last_try,
                    "lastRefusal": k.last_refusal.as_ref().map(|r| json!({ "at": r.at, "why": r.why, "note": r.note })),
                    "recorded": k.recorded,
                    "askDone": k.ask_done,
                    "running": k.running,
                    "held": k.held,
                    "moved": k.moved,
                    "taken": k.taken.as_ref().map(|t| json!({ "id": t.id, "digest": t.digest,
                        "files": t.files, "at": t.at, "changes": t.changes })),
                    "settling": k.settling.as_ref().map(|s| json!({ "digest": s.digest, "at": s.at })),
                }),
            )
        })
        .collect();
    json!({ "version": VERSION, "agents": agents, "list": state.list })
}

fn from_json(value: &Value) -> Option<State> {
    let mut agents = BTreeMap::new();
    for (folder, k) in value["agents"].as_object()? {
        let opt_str = |v: &Value| -> Option<Option<String>> {
            match v {
                Value::Null => Some(None),
                Value::String(s) => Some(Some(s.clone())),
                _ => None,
            }
        };
        let last_start = match &k["lastStart"] {
            Value::Null => None,
            v => Some((v["at"].as_i64()?, Cause::of(v["by"].as_str()?)?)),
        };
        let last_refusal = match &k["lastRefusal"] {
            Value::Null => None,
            v => Some(Refused {
                at: v["at"].as_i64()?,
                why: v["why"].as_str()?.to_owned(),
                note: v["note"].as_str()?.to_owned(),
            }),
        };
        // Both absent in a file written before an agent could follow its
        // folder.
        let taken = match &k["taken"] {
            Value::Null => None,
            v => Some(Taken {
                id: v["id"].as_str()?.to_owned(),
                digest: v["digest"].as_str()?.to_owned(),
                files: v["files"]
                    .as_object()?
                    .iter()
                    .map(|(rel, sha)| Some((rel.clone(), sha.as_str()?.to_owned())))
                    .collect::<Option<_>>()?,
                at: v["at"].as_i64()?,
                changes: v["changes"].as_str()?.to_owned(),
            }),
        };
        let settling = match &k["settling"] {
            Value::Null => None,
            v => Some(Seen {
                digest: v["digest"].as_str()?.to_owned(),
                at: v["at"].as_i64()?,
            }),
        };
        agents.insert(
            PathBuf::from(folder),
            Kept {
                id: k["id"].as_str()?.to_owned(),
                last_start,
                last_try: match &k["lastTry"] {
                    Value::Null => None,
                    v => Some(v.as_i64()?),
                },
                last_refusal,
                recorded: opt_str(&k["recorded"])?,
                ask_done: opt_str(&k["askDone"])?,
                running: k["running"].as_bool()?,
                held: opt_str(&k["held"])?,
                moved: k["moved"]
                    .as_array()?
                    .iter()
                    .map(|m| m.as_str().map(str::to_owned))
                    .collect::<Option<_>>()?,
                taken,
                settling,
            },
        );
    }
    Some(State {
        agents,
        list: match &value["list"] {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_reads_back_as_it_was_written() {
        let mut state = State::default();
        state.agents.insert(
            PathBuf::from("/ws/agents/desk"),
            Kept {
                id: "a1".into(),
                last_start: Some((10, Cause::Outbox)),
                last_try: Some(10),
                last_refusal: Some(Refused {
                    at: 5,
                    why: "changed".into(),
                    note: "worker.py changed".into(),
                }),
                recorded: Some("sha256:x".into()),
                ask_done: Some("k".into()),
                running: true,
                held: None,
                moved: vec!["main:apps/desk/data/outbox".into()],
                taken: Some(Taken {
                    id: "b2".into(),
                    digest: "sha256:y".into(),
                    files: BTreeMap::from([("run/run.sh".into(), "ab".into())]),
                    at: 9,
                    changes: "run/run.sh changed".into(),
                }),
                settling: Some(Seen {
                    digest: "sha256:z".into(),
                    at: 12,
                }),
            },
        );
        assert_eq!(from_json(&to_json(&state)), Some(state));
    }

    /// The file of a service from before an agent could follow its folder:
    /// one that could not be read would lose each `start` it carried out.
    #[test]
    fn a_file_with_nothing_of_following_is_read_whole() {
        let mut state = State::default();
        state.agents.insert(PathBuf::from("/a"), Kept::default());
        let mut value = to_json(&state);
        let kept = value["agents"]["/a"].as_object_mut().unwrap();
        kept.remove("taken");
        kept.remove("settling");
        assert_eq!(from_json(&value), Some(state));
    }
}
