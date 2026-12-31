//! The service (decision 51): at each look it reads the list again,
//! looks at each watched outbox's entries, and starts what is due — at an
//! agent's rhythm, after a change in its outbox once the gap has passed,
//! and at the user's `start` — each only as the user enabled it, from the
//! copy of its folder the companion keeps: the one `enable` made, or, for
//! an agent enabled with `--follow`, one of the folder as it is now. The
//! time of each look is given: nothing here reads the clock.

use crate::artidir::Artidir;
use crate::digest::{self, Refusal as TreeRefusal};
use crate::kept::{self, Unmade};
use crate::list::{self, Entry};
use crate::place::{self, Away, MOVED, Watch};
use crate::record;
use crate::state::{self, Cause, Kept, Refused, Seen, State, Taken};
use crate::taking;
use artidir_base::time::{stamp, unix};
use artidir_fs::folder::Folder;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::SystemTime;

/// How many runs the service keeps going at once; a start due beyond it
/// waits.
pub const AT_ONCE: usize = 4;
/// How long a folder that is followed stays as it is, in seconds, before
/// a change to it runs: one half saved does not.
pub const SETTLE_SECONDS: i64 = 30;
/// What holds a start that is due while it settles.
const SETTLING: &str = "its folder changed, and is taken once it stays as it is for thirty seconds";
/// The most bytes of an agent's log before it starts anew.
const LOG_MAX: u64 = 1024 * 1024;

/// How a run is started: the shell that runs `run/run.sh`, and the small
/// fixed environment it gets, as the system's service manager gives one.
#[derive(Debug, Clone)]
pub struct Runs {
    pub shell: PathBuf,
    pub env: Vec<(OsString, OsString)>,
}

/// What looking at an outbox found.
enum Look {
    Names(BTreeSet<OsString>),
    /// Its folder is no longer where it was when it was enabled.
    Moved,
    /// Its folder could not be listed: what was seen before stands.
    Failed,
}

pub struct Service {
    home: PathBuf,
    artidir: Artidir,
    runs: Runs,
    at_once: usize,
    /// The runs it started and that may still be going, by the agent's
    /// folder, each with the id of the enabling whose copy it runs.
    children: BTreeMap<PathBuf, Child>,
    looks: BTreeMap<(PathBuf, String), BTreeSet<OsString>>,
    pending: BTreeSet<PathBuf>,
    state: State,
    /// Whether the service's own file was absent or could not be read,
    /// and no look has read the list since: the `start`s it had carried
    /// out are lost, so none listed then is taken.
    lost: bool,
}

/// What one look did, for its caller and its tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Done {
    pub started: Vec<(PathBuf, Cause)>,
    pub refused: Vec<PathBuf>,
}

impl Service {
    /// A service, from its own file. When that file is absent or cannot
    /// be read, every `start` listed now is taken as carried out: one
    /// asked of an earlier service may have been, and is never taken
    /// twice. `serve` makes it before it takes its lock, so no `start`
    /// asked of it can be listed yet.
    pub fn new(home: PathBuf, artidir: Artidir, runs: Runs, at_once: usize) -> Service {
        let (state, lost) = match state::read(&home) {
            state::Read::State(state) => (state, false),
            state::Read::Absent | state::Read::Unreadable => (State::default(), true),
        };
        let mut service = Service {
            home,
            artidir,
            runs,
            at_once,
            children: BTreeMap::new(),
            looks: BTreeMap::new(),
            pending: BTreeSet::new(),
            state,
            lost,
        };
        if service.lost {
            service.take_listed_asks();
        }
        service
    }

    /// Takes every `start` listed now as carried out, when the list can
    /// be read; until then, the service stays `lost`.
    fn take_listed_asks(&mut self) {
        let Ok(lock) = list::lock_file(&self.home) else {
            return;
        };
        if lock.lock_shared().is_err() {
            return;
        }
        if let Ok(list) = list::read(&self.home) {
            for entry in list.agents() {
                let kept = self.state.agents.entry(entry.folder.clone()).or_default();
                kept.id = entry.id.clone();
                kept.ask_done = entry.ask.clone();
            }
            self.lost = false;
        }
        let _ = File::unlock(&lock);
    }

    /// Whether a run this service started for `folder` is still going.
    pub fn running(&self, folder: &Path) -> bool {
        self.children.contains_key(folder)
    }

    /// Waits for every run this service started, for a caller that ends.
    pub fn wait_all(&mut self) {
        for (folder, mut child) in std::mem::take(&mut self.children) {
            let _ = child.wait();
            if let Some(kept) = self.state.agents.get_mut(&folder) {
                kept.running = false;
            }
        }
        let _ = state::write(&self.home, &self.state);
    }

    /// One look, at `now`.
    pub fn tick(&mut self, now: SystemTime) -> Done {
        let now = unix(now);
        let before = self.state.clone();
        let mut done = Done::default();
        self.reap();
        let lock = list::lock_file(&self.home);
        let held = lock
            .as_ref()
            .map(|f| f.lock_shared().is_ok())
            .unwrap_or(false);
        let list = if held {
            list::read(&self.home).map_err(|e| e.0)
        } else {
            Err("the list's lock could not be taken".to_owned())
        };
        match list {
            Err(why) => self.state.list = Some(why),
            Ok(list) => {
                self.state.list = None;
                let mut agents: Vec<&Entry> = list.agents().collect();
                agents.sort_by(|a, b| a.folder.cmp(&b.folder));
                let listed: BTreeSet<PathBuf> = agents.iter().map(|a| a.folder.clone()).collect();
                for entry in agents {
                    self.consider(entry, now, &mut done);
                }
                self.state
                    .agents
                    .retain(|folder, _| listed.contains(folder));
                self.looks.retain(|(folder, _), _| listed.contains(folder));
                self.pending.retain(|folder| listed.contains(folder));
                // A copy no entry names goes, but one a run still holds.
                if list.entries.iter().all(Result::is_ok) {
                    kept::sweep(&self.home, &self.state.copies(list.agents()));
                }
                // What was lost is settled only by a look that read the list.
                self.lost = false;
            }
        }
        // Under the lock: a command that sweeps the copies reads there which
        // of them a folder that is followed runs from.
        if self.state != before {
            let _ = state::write(&self.home, &self.state);
        }
        if let Ok(file) = &lock {
            let _ = File::unlock(file);
        }
        done
    }

    /// Ends what has ended among the runs it started.
    fn reap(&mut self) {
        let ended: Vec<PathBuf> = self
            .children
            .iter_mut()
            .filter_map(|(folder, child)| match child.try_wait() {
                Ok(None) => None,
                _ => Some(folder.clone()),
            })
            .collect();
        for folder in ended {
            self.children.remove(&folder);
            if let Some(kept) = self.state.agents.get_mut(&folder) {
                kept.running = false;
            }
        }
    }

    fn consider(&mut self, entry: &Entry, now: i64, done: &mut Done) {
        let lost = self.lost;
        let kept = self.state.agents.entry(entry.folder.clone()).or_default();
        if kept.id != entry.id {
            // A new enabling: what was kept of an earlier one goes, but
            // its last start, from which the rhythm counts.
            let last_start = kept.last_start;
            *kept = Kept {
                id: entry.id.clone(),
                last_start,
                last_try: last_start.map(|(at, _)| at),
                running: self.children.contains_key(&entry.folder),
                ..Kept::default()
            };
            if lost {
                kept.ask_done = entry.ask.clone();
            }
        }
        // A clock that went back: what is to come counts from now, so the
        // service neither starts at each look nor waits for the old time.
        if kept.last_try.unwrap_or(entry.enabled) > now {
            kept.last_try = Some(now);
        }
        // The outboxes.
        let mut moved = Vec::new();
        let mut changed = false;
        for watch in &entry.watches {
            let key = (entry.folder.clone(), watch.reference.clone());
            match look(watch) {
                Look::Names(names) => {
                    let seen = self.looks.get(&key);
                    if names.iter().any(|n| seen.is_none_or(|s| !s.contains(n))) {
                        changed = true;
                    }
                    self.looks.insert(key, names);
                }
                Look::Moved => moved.push(watch.reference.clone()),
                Look::Failed => {}
            }
        }
        kept.moved = moved;
        if changed {
            self.pending.insert(entry.folder.clone());
        }
        // What is due.
        let base = kept.last_try.unwrap_or(entry.enabled);
        let asked = entry.ask.is_some() && entry.ask != kept.ask_done;
        let rhythm = entry
            .every
            .as_ref()
            .is_some_and(|(_, minutes)| now >= base + i64::from(*minutes) * 60);
        let outbox = self.pending.contains(&entry.folder)
            && kept.last_try.is_none_or(|at| now >= at + entry.gap as i64);
        let cause = if asked {
            Cause::Start
        } else if rhythm {
            Cause::Rhythm
        } else if outbox {
            Cause::Outbox
        } else {
            kept.held = None;
            return;
        };
        if self.children.contains_key(&entry.folder) {
            kept.held = Some("its last run is still going".to_owned());
            return;
        }
        if self.children.len() >= self.at_once {
            kept.held = Some(format!("{} runs are going", self.children.len()));
            return;
        }
        let verified = if entry.follow {
            follow(&self.home, &self.artidir, entry, kept, now)
        } else {
            Some(verify(&self.home, entry))
        };
        // A folder that settles keeps what it was due for.
        let Some(verified) = verified else {
            kept.held = Some(SETTLING.to_owned());
            return;
        };
        kept.held = None;
        // What it was due for is taken, started or refused.
        kept.last_try = Some(now);
        kept.ask_done = entry.ask.clone();
        self.pending.remove(&entry.folder);
        match verified {
            Ok(copy) => {
                kept.recorded = None;
                match start(&self.home, &self.runs, entry, &copy, now) {
                    Ok(child) => {
                        kept.last_start = Some((now, cause));
                        kept.running = true;
                        self.children.insert(entry.folder.clone(), child);
                        done.started.push((entry.folder.clone(), cause));
                    }
                    Err(e) => {
                        kept.last_refusal = Some(Refused {
                            at: now,
                            why: "not_started".to_owned(),
                            note: format!("run/run.sh could not be started: {e}"),
                        });
                        done.refused.push(entry.folder.clone());
                    }
                }
            }
            Err(refusal) => {
                if let Some(key) = refusal
                    .key
                    .as_ref()
                    .filter(|k| kept.recorded.as_ref() != Some(*k))
                    && let Some(held) = refusal.held.as_ref()
                    && record::write_failed(held, now, &refusal.note).is_ok()
                {
                    kept.recorded = Some(key.clone());
                }
                kept.last_refusal = Some(Refused {
                    at: now,
                    why: refusal.why.to_owned(),
                    note: refusal.note,
                });
                done.refused.push(entry.folder.clone());
            }
        }
    }
}

/// Why an agent was not started: its code, what it says, the change it
/// names, which is recorded once, the agent's folder, held open, to
/// record it in, and what a look found when only the folder differs: its
/// digest, or why none could be taken.
struct NotAsEnabled {
    why: &'static str,
    note: String,
    key: Option<String>,
    held: Option<Folder>,
    differs: Option<String>,
}

fn refused(why: &'static str, note: String, key: Option<String>) -> NotAsEnabled {
    NotAsEnabled {
        why,
        note,
        key,
        held: None,
        differs: None,
    }
}

/// The copy to run of an agent that follows its folder (`run/README.md`):
/// the one last taken while the folder is as it was then, else one taken
/// anew, once two looks [`SETTLE_SECONDS`] apart give the same digest.
/// None while it settles.
fn follow(
    home: &Path,
    artidir: &Artidir,
    entry: &Entry,
    kept: &mut Kept,
    now: i64,
) -> Option<Result<PathBuf, NotAsEnabled>> {
    if let Some(seen) = kept.settling.clone().filter(|seen| seen.at <= now) {
        if now < seen.at + SETTLE_SECONDS {
            return None;
        }
        match take_anew(home, artidir, entry, &kept.current(entry), &seen, now) {
            Ok(Some(taken)) => {
                kept.taken = Some(taken);
                kept.settling = None;
            }
            // It moved on meanwhile: the next look sees what it is.
            Ok(None) => {
                kept.settling = None;
                return None;
            }
            // The next start looks anew, and waits as this one did.
            Err(refusal) => {
                kept.settling = None;
                return Some(Err(refusal));
            }
        }
    }
    let verified = verify(home, &kept.current(entry));
    if let Err(refusal) = &verified
        && let Some(digest) = &refusal.differs
    {
        kept.settling = Some(Seen {
            digest: digest.clone(),
            at: now,
        });
        return None;
    }
    Some(verified)
}

/// Takes the folder of `entry` anew, under every rule of `enable`, when
/// its digest is still the one `seen`: a new copy, made from the bytes the
/// digest is taken of. None when it is another by now.
fn take_anew(
    home: &Path,
    artidir: &Artidir,
    entry: &Entry,
    current: &Entry,
    seen: &Seen,
    now: i64,
) -> Result<Option<Taken>, NotAsEnabled> {
    let held = open(entry)?;
    let not_taken = |why: &'static str, what: &str, held: Folder| NotAsEnabled {
        held: Some(held),
        ..refused(
            why,
            changed_note(true, what),
            Some(format!("{}: {what}", seen.digest)),
        )
    };
    if let Err(what) = taking::judge(artidir, &held, &entry.folder, true) {
        return Err(not_taken("changed", &what, held));
    }
    let id = random_hex(16);
    match kept::make(home, &id, &held, &entry.folder) {
        Ok(tree) if tree.digest == seen.digest => Ok(Some(Taken {
            id,
            at: now,
            changes: digest::changes(&current.files, &tree.files).join(", "),
            digest: tree.digest,
            files: tree.files,
        })),
        Ok(_) => {
            kept::remove(home, &id);
            Ok(None)
        }
        Err(refusal) => Err(not_taken(why_of(&refusal), &refusal.words(), held)),
    }
}

/// The code of a folder no digest could be taken of.
fn why_of(refusal: &TreeRefusal) -> &'static str {
    match refusal {
        TreeRefusal::Unreadable(..) => "unreadable",
        _ => "changed",
    }
}

/// Opens the agent's folder at its place, or says why nothing starts.
fn open(entry: &Entry) -> Result<Folder, NotAsEnabled> {
    place::open(&entry.folder).map_err(|away| match away {
        Away::Gone => refused("gone", "Its folder is gone.".to_owned(), None),
        // A link at the folder or above it: nothing is read, started, or
        // recorded through it.
        Away::Moved => refused("changed", changed_note(false, MOVED), None),
        Away::NotAFolder => refused(
            "changed",
            changed_note(false, "its folder is no longer a folder"),
            Some("refused:not a folder".to_owned()),
        ),
        Away::Unreadable(why) => {
            let refusal = TreeRefusal::Unreadable(".".to_owned(), why);
            refused(
                "unreadable",
                changed_note(entry.follow, &refusal.words()),
                Some(refusal.key()),
            )
        }
    })
}

/// Whether the agent's folder, and the copy of it the companion keeps,
/// are as `entry` says (decision 51), as the user enabled it or as it was
/// last taken: the copy to run.
fn verify(home: &Path, entry: &Entry) -> Result<PathBuf, NotAsEnabled> {
    // Opened once at its place; everything below goes through what this
    // holds, so a link put in since leads nothing.
    let held = open(entry)?;
    let with_held = |refusal: NotAsEnabled, held: Folder| NotAsEnabled {
        held: Some(held),
        ..refusal
    };
    match digest::take(&held) {
        Ok(tree) if tree.digest == entry.digest => {}
        Ok(tree) => {
            let changes = digest::changes(&entry.files, &tree.files);
            let refusal = NotAsEnabled {
                differs: Some(tree.digest.clone()),
                ..refused(
                    "changed",
                    changed_note(false, &digest::shown(&changes)),
                    Some(tree.digest),
                )
            };
            return Err(with_held(refusal, held));
        }
        Err(refusal) => {
            let refusal = NotAsEnabled {
                differs: Some(refusal.key()),
                ..refused(
                    why_of(&refusal),
                    changed_note(entry.follow, &refusal.words()),
                    Some(refusal.key()),
                )
            };
            return Err(with_held(refusal, held));
        }
    }
    let copy = match kept::check(home, entry) {
        Ok(copy) => copy,
        Err(not) => {
            let refusal = refused("copy_changed", copy_note(&not.words), Some(not.key));
            return Err(with_held(refusal, held));
        }
    };
    match kept::own_folders(&held) {
        Ok(()) => Ok(copy),
        Err(Unmade::Changed(what)) => {
            let refusal = refused(
                "changed",
                changed_note(entry.follow, &what),
                Some(format!("refused:{what}")),
            );
            Err(with_held(refusal, held))
        }
        Err(Unmade::Cannot(what)) => Err(refused(
            "not_started",
            format!("artidir-run started nothing: {what}."),
            None,
        )),
    }
}

/// What a start refused for the agent's folder says: `what`, and what to
/// do, which for a folder that is `followed` is to mend it alone.
fn changed_note(followed: bool, what: &str) -> String {
    if followed {
        return format!(
            "artidir-run started nothing: it follows this agent's folder, and cannot take it as it is now ({what}). Mend that, and its next start takes it."
        );
    }
    format!(
        "artidir-run started nothing: this agent's folder is not as it was when it was enabled ({what}). Read what changed; if it is what you meant, run artidir-run enable again."
    )
}

fn copy_note(what: &str) -> String {
    format!(
        "artidir-run started nothing: the copy of this agent's folder it keeps to run is not as it was when the agent was enabled ({what}). Run artidir-run enable again."
    )
}

/// What an outbox's folder holds now: the names in it, never a file read,
/// listed in the folder opened at its place (`place::open`).
fn look(watch: &Watch) -> Look {
    match place::open(&watch.real) {
        Err(Away::Gone) => Look::Names(BTreeSet::new()),
        Err(Away::Moved | Away::NotAFolder) => Look::Moved,
        Err(Away::Unreadable(_)) => Look::Failed,
        Ok(held) => match held.names() {
            // A hidden name is a writer's file on its way in, never an
            // outbox file (`spec/format.md` §3.5).
            Ok(names) => Look::Names(
                names
                    .into_iter()
                    .filter(|name| !name.as_bytes().starts_with(b"."))
                    .collect(),
            ),
            Err(_) => Look::Failed,
        },
    }
}

/// Starts `run/run.sh` of the copy at `copy`, from the copy, in its own
/// process group, with the fixed environment and a new `ARTIDIR_RUN`, and
/// the copy's hold as its standard input: the copy stays while the run
/// goes, though this service ends first.
fn start(home: &Path, runs: &Runs, entry: &Entry, copy: &Path, now: i64) -> std::io::Result<Child> {
    let logs = home.join("logs");
    std::fs::create_dir_all(&logs)?;
    let log_path = logs.join(format!("{}.log", log_name(&entry.reference)));
    if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(&log_path, log_path.with_extension("log.1"));
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let err = log.try_clone()?;
    let held = kept::hold(copy)?;
    Command::new(&runs.shell)
        .arg(copy.join("run/run.sh"))
        .current_dir(copy)
        .env_clear()
        .envs(runs.env.iter().map(|(k, v)| (k, v)))
        .env("ARTIDIR_RUN", run_id(now))
        // The agent's own folder, as it was checked before this start: a
        // run that executes the copy learns where it may write from this,
        // never from a link.
        .env("ARTIDIR_RUN_FOLDER", &entry.folder)
        .stdin(Stdio::from(held))
        .stdout(log)
        .stderr(err)
        .process_group(0)
        .spawn()
}

/// The name of an agent's log, from its Ref: `main-agents-desk`.
pub fn log_name(reference: &str) -> String {
    reference
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
                c
            } else if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// A random hex text of `n` characters, from the hasher std seeds anew in
/// each process.
pub fn random_hex(n: usize) -> String {
    let mut out = String::new();
    let mut counter = 0u64;
    while out.len() < n {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(counter);
        hasher.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", hasher.finish()));
        counter += 1;
    }
    out.truncate(n);
    out
}

/// A run's id, of an outbox id's grammar (`spec/refs-and-storage.md` §8):
/// `20261219t101500-3f9a0c1e`.
pub fn run_id(now: i64) -> String {
    format!(
        "{}-{}",
        stamp(now).trim_end_matches('Z').to_lowercase(),
        random_hex(8)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_id_has_an_outbox_ids_grammar() {
        let id = run_id(1_797_675_300);
        assert!(id.starts_with("20261219t101500-"), "{id}");
        assert_eq!(id.len(), 24);
        assert!(artidir_base::grammar::is_name(&id), "{id}");
        assert_ne!(run_id(0), run_id(0));
        assert_eq!(log_name("main:agents/Desk_1"), "main-agents-desk-1");
    }
}
