//! `core/prefs`: settings files in machine state (`spec/refs-and-storage.md`
//! §6). Every artidir process shares them, so each changes only through the
//! digest-guarded replace of §5.1 (or a no-clobber create), retried when
//! another process wrote in between. A file that does not parse is never
//! overwritten: it reads as absent, and a change to it is refused.

use crate::ctx::Ctx;
use crate::fsroot::{FsError, Root};
use crate::limits::Limit;
use crate::refs::{OwnRoot, Rel};
use crate::store::{self, NoHistory, Revision, StoreError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// The largest settings file read (`spec/limits.md`).
pub(crate) const SETTINGS: Limit = crate::limits::SETTINGS;
/// How many times a change is tried again after another writer.
const ATTEMPTS: usize = 8;

/// Why a settings file could not be read or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SettingsError {
    /// The file is there but is not what it should hold; it is left as it
    /// is.
    Invalid,
    /// Other writers kept changing it.
    Busy,
    Store(StoreError),
}

impl From<StoreError> for SettingsError {
    fn from(error: StoreError) -> SettingsError {
        SettingsError::Store(error)
    }
}

/// A settings file's value and revision; none when it is absent.
pub(crate) fn load<T: DeserializeOwned>(
    ctx: &Ctx,
    root: &Root,
    name: &str,
) -> Result<Option<(T, Revision)>, SettingsError> {
    let rel = Rel::parse(name).map_err(|_| SettingsError::Invalid)?;
    match store::read(ctx, root, &rel, SETTINGS, &|_| true) {
        Ok(read) => serde_json::from_slice(&read.bytes)
            .map(|value| Some((value, read.revision)))
            .map_err(|_| SettingsError::Invalid),
        Err(StoreError::Fs(FsError::NotFound)) => Ok(None),
        Err(StoreError::TooLarge { .. }) => Err(SettingsError::Invalid),
        Err(error) => Err(error.into()),
    }
}

/// Changes within this process, one at a time, so they never race each
/// other; another process's change is met by the guard and tried again.
static UPDATING: Mutex<()> = Mutex::new(());

#[cfg(test)]
thread_local! {
    /// Whether this thread holds `UPDATING`.
    static UPDATING_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Changes a settings file with `change`, starting from its value or the
/// default when it is absent, and writes it back guarded by the revision it
/// read. Returns the value written.
pub(crate) fn update<T: DeserializeOwned + Serialize + Default>(
    ctx: &Ctx,
    root: &Root,
    name: &str,
    mut change: impl FnMut(&mut T),
) -> Result<T, SettingsError> {
    let rel = Rel::parse(name).map_err(|_| SettingsError::Invalid)?;
    // Every update of the process waits on this lock, so no check under it
    // asks a device's question, which may read the disk: it is asked
    // here, right before.
    ctx.check().map_err(StoreError::from)?;
    let _one_at_a_time = UPDATING.lock().unwrap_or_else(PoisonError::into_inner);
    #[cfg(test)]
    let _here = crate::testing::Here::mark(&UPDATING_HERE);
    let ctx = &ctx.unstanding();
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(1 << attempt.min(6)));
        }
        let loaded = load::<T>(ctx, root, name)?;
        let (mut value, base) = match loaded {
            Some((value, revision)) => (value, Some(revision)),
            None => (T::default(), None),
        };
        change(&mut value);
        let mut bytes = serde_json::to_vec_pretty(&value).map_err(|_| SettingsError::Invalid)?;
        bytes.push(b'\n');
        let written = match &base {
            Some(base) => {
                store::replace(ctx, root, &rel, &bytes, base, &|_| true, &NoHistory).map(|_| ())
            }
            None => store::create(ctx, root, &rel, &bytes, None, &|_| true, &NoHistory).map(|_| ()),
        };
        match written {
            Ok(()) => return Ok(value),
            Err(StoreError::Conflict { .. } | StoreError::Fs(FsError::Exists)) => continue,
            Err(StoreError::Fs(FsError::NotFound)) if base.is_some() => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(SettingsError::Busy)
}

/// `consents.json`: consent records, one per app's Ref — the exact host
/// list the user accepted, the folder the user bound to each of the app's
/// folder requests, the file bound to each of its database requests, the
/// key bound to each of its key requests, and the lists its page may read (`spec/capabilities.md` §5) — each held for the
/// folder they were given to.
pub(crate) const CONSENTS: &str = "consents.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Consents {
    #[serde(default = "version")]
    pub(crate) version: u32,
    #[serde(default)]
    pub(crate) consents: Vec<Consent>,
}

/// One app's record. Its hosts, its bound folders and databases, and its
/// keys were given to one folder at the app's Ref, whose identity it holds, and
/// give nothing while the folder there has another, nor where the system
/// gives none (`spec/capabilities.md` §5). A record without one, as a
/// core from before identities writes it, gives nothing until the user
/// says yes again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Consent {
    #[serde(rename = "ref")]
    pub(crate) app: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) folder: Option<Identity>,
    /// Written even when empty: a reader from before folders needs it.
    #[serde(default)]
    pub(crate) hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) folders: Vec<Binding>,
    /// The lists of `catalog` the user gave the app's page
    /// (`spec/format.md` §3.6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) catalog: Vec<Given>,
    /// The keys the user bound to the app's key requests
    /// (`spec/format.md` §3.9).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) keys: Vec<KeyBinding>,
    /// The databases the user bound to the app's database requests
    /// (`spec/format.md` §3.11).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) databases: Vec<DatabaseBinding>,
}

/// One bound database: the request's name and the file's Ref.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DatabaseBinding {
    pub(crate) name: String,
    pub(crate) file: String,
}

/// One key the user bound to a key request of an app: the request's name,
/// the user's name for the key, as `artidir-keys` keeps it, and the host
/// the request named when they bound it. It gives nothing while the
/// manifest names that request at another host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeyBinding {
    pub(crate) name: String,
    pub(crate) key: String,
    pub(crate) host: String,
}

/// A list the user gave an app's page, by name, with the folder `main` was
/// and the folder the app's own source was when they gave it, and the
/// identity of the app's folder: the list reads `main:apps`, and the
/// app's Ref names it in its source, so it gives nothing while either is
/// another folder, however it came to change, nor to another folder made
/// at the app's Ref (`spec/capabilities.md` §5). A record without
/// `source`, or without `folder`, gives nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Given {
    pub(crate) name: String,
    pub(crate) main: PathBuf,
    #[serde(default)]
    pub(crate) source: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) folder: Option<Identity>,
}

/// The identity of an app's folder, read from the folder the core opened:
/// its inode and when it came to be. Not its device, which a mount assigns;
/// the source's folder ties it to its volume. Another folder made at the
/// same Ref has another, even where the system gives a removed folder's
/// inode to a new one, since it came to be later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Identity {
    pub(crate) inode: u64,
    pub(crate) born: Born,
}

/// When a folder came to be: whole seconds since 1970 and the nanoseconds
/// past them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Born {
    pub(crate) secs: i64,
    pub(crate) nanos: u32,
}

/// What a look at machine state's folder finds before a core's start
/// opens anything in it. The start and `artidir doctor`, which writes
/// nothing, both judge it by [`state_folder`], so a start fails where
/// doctor says it would (`spec/cli.md` §2.1).
pub(crate) enum StateFolder {
    /// Nothing is at its path: the start makes it.
    Absent,
    /// It opens, and can be searched.
    Opens(Root),
    /// Something is at its path, or its path cannot be looked at, and it
    /// does not open as a folder that can be searched: a file in its
    /// place, or a folder whose permissions refuse reading or searching
    /// it. The start fails, the machine-state folder cannot be opened.
    Unopened,
}

/// Judges machine state's folder at `state`: [`StateFolder`]. It is
/// opened as the start opens it, then opened again from within, which
/// takes searching it, as every name the start opens in it does.
pub(crate) fn state_folder(ctx: &Ctx, state: &Path) -> StateFolder {
    // A root that does not open tells no absence from a folder that
    // refuses it: the path's own error does, as the system gives it.
    if let Err(error) = crate::fsroot::folder::Folder::open(state) {
        return if error.kind() == std::io::ErrorKind::NotFound {
            StateFolder::Absent
        } else {
            StateFolder::Unopened
        };
    }
    let Ok(root) = Root::open(ctx, crate::refs::SourceId::own(OwnRoot::State), state) else {
        return StateFolder::Unopened;
    };
    match root.open_dir(ctx, &Rel::root()) {
        Ok(_) => StateFolder::Opens(root),
        Err(_) => StateFolder::Unopened,
    }
}

/// The hint of machine state that cannot be opened, one source for the
/// start and for doctor: where machine state is found (`spec/cli.md` §4).
pub(crate) const STATE_HINT: &str = "Machine state is the platform's folder unless ARTIDIR_STATE_DIR names another, and the workspace is ~/ArtidirSpace unless ARTIDIR_WORKSPACE names another.";

impl Identity {
    /// The identity of the open folder `dir`: none where the system gives
    /// no birth time for it.
    pub(crate) fn of(dir: &crate::fsroot::OpenDir) -> Option<Identity> {
        let born = dir.born()?;
        Some(Identity {
            inode: dir.identity().1,
            born: Born {
                secs: born.secs,
                nanos: born.nanos,
            },
        })
    }
}

/// The folders a list is given for and read against: the one `main` is,
/// and the one the app's own source is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GivenAt<'a> {
    pub(crate) main: &'a Path,
    pub(crate) source: &'a Path,
}

impl Consent {
    /// A record of the app at `app` that holds nothing yet.
    pub(crate) fn empty(app: &str) -> Consent {
        Consent {
            app: app.to_owned(),
            folder: None,
            hosts: Vec::new(),
            folders: Vec::new(),
            catalog: Vec::new(),
            keys: Vec::new(),
            databases: Vec::new(),
        }
    }

    /// Whether it holds nothing, and so is no record to keep.
    pub(crate) fn is_empty(&self) -> bool {
        self.hosts.is_empty()
            && self.folders.is_empty()
            && self.catalog.is_empty()
            && self.keys.is_empty()
            && self.databases.is_empty()
    }

    /// Whether what its identity keys was given to the folder `folder`.
    pub(crate) fn held_for(&self, folder: Option<Identity>) -> bool {
        folder.is_some() && self.folder == folder
    }

    /// Makes it the record of the folder `folder`, before something is
    /// given to that folder: a record held for another folder, or for
    /// none, loses what was given to that one, so a yes to the folder now
    /// at the Ref never carries over what the user gave the folder that
    /// was there. Each list stays, under its own identity.
    pub(crate) fn hold_for(&mut self, folder: Identity) {
        if self.folder != Some(folder) {
            self.hosts.clear();
            self.folders.clear();
            self.keys.clear();
            self.databases.clear();
            self.folder = Some(folder);
        }
    }
}

/// One bound folder: the request's name, the folder's Ref, and the user's
/// answer to a request that asks to write there as well, once given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Binding {
    pub(crate) name: String,
    pub(crate) folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) write: Option<bool>,
}

fn version() -> u32 {
    1
}

impl Default for Consents {
    fn default() -> Consents {
        Consents {
            version: version(),
            consents: Vec::new(),
        }
    }
}

impl Consents {
    /// Whether the user consented to exactly `hosts` for the app at `app`,
    /// given to the folder whose identity is `folder`.
    pub(crate) fn granted(&self, app: &str, hosts: &[String], folder: Option<Identity>) -> bool {
        self.consents
            .iter()
            .any(|c| c.app == app && c.held_for(folder) && c.hosts == hosts)
    }

    /// The folder bound to the request `name` of the app at `app`, given
    /// to the folder whose identity is `folder`.
    pub(crate) fn bound(
        &self,
        app: &str,
        name: &str,
        folder: Option<Identity>,
    ) -> Option<&Binding> {
        self.consents
            .iter()
            .filter(|c| c.app == app && c.held_for(folder))
            .flat_map(|c| &c.folders)
            .find(|binding| binding.name == name)
    }

    /// The database bound to the request `name` of the app at `app`, given
    /// to the folder whose identity is `folder`.
    pub(crate) fn database(&self, app: &str, name: &str, folder: Option<Identity>) -> Option<&str> {
        self.consents
            .iter()
            .filter(|c| c.app == app && c.held_for(folder))
            .flat_map(|c| &c.databases)
            .find(|binding| binding.name == name)
            .map(|binding| binding.file.as_str())
    }

    /// The key bound to the request `name` of the app at `app`, given to
    /// the folder whose identity is `folder`.
    pub(crate) fn key(
        &self,
        app: &str,
        name: &str,
        folder: Option<Identity>,
    ) -> Option<&KeyBinding> {
        self.consents
            .iter()
            .filter(|c| c.app == app && c.held_for(folder))
            .flat_map(|c| &c.keys)
            .find(|binding| binding.name == name)
    }

    /// Whether the user gave the page of the app at `app` the list `name`
    /// while `main` and the app's source were the folders they are now, to
    /// the folder whose identity is `folder`.
    pub(crate) fn listed(
        &self,
        app: &str,
        name: &str,
        at: Option<GivenAt<'_>>,
        folder: Option<Identity>,
    ) -> bool {
        let (Some(at), Some(folder)) = (at, folder) else {
            return false;
        };
        self.consents.iter().any(|c| {
            c.app == app
                && c.catalog.iter().any(|g| {
                    g.name == name
                        && g.main.as_path() == at.main
                        && g.source.as_path() == at.source
                        && g.folder == Some(folder)
                })
        })
    }

    /// Changes the record of the app at `app`, making one when it has
    /// none, and drops it when the change leaves it holding nothing. An
    /// app has one record: a second, which only a hand could have written,
    /// goes, so that what the user takes back is not still granted by it.
    pub(crate) fn change(&mut self, app: &str, change: impl FnOnce(&mut Consent)) {
        let mut first = None;
        self.consents.retain(|c| {
            if c.app != app {
                return true;
            }
            if first.is_none() {
                first = Some(c.clone());
            }
            false
        });
        let mut record = first.unwrap_or_else(|| Consent::empty(app));
        change(&mut record);
        if !record.is_empty() {
            self.consents.push(record);
        }
    }
}

#[cfg(test)]
mod tests;
