//! `core/held`: keeps the version each app of the workspace has now of its
//! own files, so that what an editor or a coding agent replaces on disk,
//! past the core, can be put back (`spec/refs-and-storage.md` §8).
//!
//! An app's own files here are its entry, `arti.json`, `README.md`, and the
//! files of its `schemas/` folder: what its author writes, and nothing its
//! `data/` holds, which comes through the core's doors. The watch tells a
//! change after it was made, so each is held before one: all of them when
//! the watch begins and once a day as changes come, and an app's again when
//! something changed in its folder. What is held is `core/history`'s.
//!
//! One thread looks, for the one host that asks for it, so that no request
//! waits on a look but as it waits on another's search. It waits until
//! changes settle, since a file is often written in steps.

use crate::catalog;
use crate::clock::Clock;
use crate::ctx::Ctx;
use crate::fsroot::{FsError, Root};
use crate::history::{HOLD_AGAIN, History};
use crate::limits::{WRITE, as_usize};
use crate::manifest::{DATA, FILE};
use crate::refs::{Ref, Rel};
use crate::scope::fold;
use crate::search::{self, Index};
use crate::store::{self, StoreError};
use crate::watch::Touch;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// The text an app's folder may explain itself in.
const README: &str = "README.md";
/// The folder an app's schemas are kept in.
const SCHEMAS: &str = "schemas";
/// How long nothing changes before a look.
const SETTLE: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1000 });
/// How long a look waits for changes to settle, at most.
const SETTLE_MAX: Duration = Duration::from_secs(10);

/// The workspace as it is now: its root and its native path, under which
/// history records.
pub(crate) type Workspace = Box<dyn Fn() -> Option<(Arc<Root>, PathBuf)> + Send>;

/// What a look is asked for.
enum Ask {
    /// Every app.
    All,
    /// What these rels name, and the apps they lie in.
    These(Vec<Rel>),
}

/// Holds the workspace's apps' own files until it is dropped.
pub(crate) struct Holder {
    asks: Option<Sender<Ask>>,
    ctx: Ctx,
    thread: Option<JoinHandle<()>>,
}

impl Holder {
    /// Starts the thread that looks; none where the system gives none.
    pub(crate) fn start(
        history: Arc<History>,
        index: Arc<Index>,
        workspace: Workspace,
        clock: Arc<dyn Clock>,
    ) -> Option<Holder> {
        let (asks, asked) = mpsc::channel();
        let ctx = Ctx::background();
        let looks = Looks {
            history,
            index,
            workspace,
            clock,
            ctx: ctx.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("artidir-held".to_owned())
            .spawn(move || looks.run(&asked))
            .ok()?;
        Some(Holder {
            asks: Some(asks),
            ctx,
            thread: Some(thread),
        })
    }

    /// Asks for a look at what `touch` says of the workspace, at once.
    pub(crate) fn touch(&self, touch: Touch<'_>) {
        let ask = match touch {
            Touch::Began | Touch::Lost => Ask::All,
            // Most changes are data's, which are not looked at; they still
            // wake the thread, for the look of the day.
            Touch::Changed(rels) => Ask::These(
                rels.iter()
                    .filter(|rel| !rel.segments().any(|s| fold(s) == DATA))
                    .cloned()
                    .collect(),
            ),
            Touch::Same(_) => Ask::These(Vec::new()),
        };
        if let Some(asks) = &self.asks {
            let _ = asks.send(ask);
        }
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.ctx.cancel();
        self.asks = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The holder as the watch reaches it: none until a host asks for one.
#[derive(Clone, Default)]
pub(crate) struct Slot(Arc<Mutex<Option<Holder>>>);

impl Slot {
    pub(crate) fn fill(&self, holder: Option<Holder>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = holder;
    }

    pub(crate) fn touch(&self, touch: Touch<'_>) {
        if let Some(holder) = &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            holder.touch(touch);
        }
    }
}

struct Looks {
    history: Arc<History>,
    index: Arc<Index>,
    workspace: Workspace,
    /// The day of a look at every app goes by it, since a machine's own
    /// count of time may stop while it sleeps.
    clock: Arc<dyn Clock>,
    ctx: Ctx,
}

impl Looks {
    fn run(&self, asked: &Receiver<Ask>) {
        let mut all_at: Option<SystemTime> = None;
        while let Ok(first) = asked.recv() {
            let mut all = false;
            let mut rels = BTreeSet::new();
            let mut add = |ask| match ask {
                Ask::All => all = true,
                Ask::These(these) => rels.extend(these),
            };
            add(first);
            let end = Instant::now() + SETTLE_MAX;
            while Instant::now() < end {
                match asked.recv_timeout(SETTLE) {
                    Ok(ask) => add(ask),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            let Some((root, path)) = (self.workspace)() else {
                continue;
            };
            let look = Look {
                ctx: &self.ctx,
                history: &self.history,
                root: &root,
                path: &path,
            };
            look.changed(&rels);
            let now = self.clock.now();
            let due = all_at.is_none_or(|at| {
                now.duration_since(at)
                    .is_ok_and(|passed| passed >= HOLD_AGAIN)
            });
            if (all || due) && look.all(&self.index).is_ok() {
                all_at = Some(now);
            }
        }
    }
}

/// One look at the workspace.
struct Look<'a> {
    ctx: &'a Ctx,
    history: &'a History,
    root: &'a Root,
    path: &'a Path,
}

impl Look<'_> {
    /// Holds the own files of every app.
    fn all(&self, index: &Index) -> Result<(), FsError> {
        for app in search::apps(self.ctx, index, self.root)? {
            self.ctx.check()?;
            self.app(&app);
        }
        Ok(())
    }

    /// Lets go of what is held of each of `rels` that is gone, and holds the
    /// own files of the apps they lie in.
    fn changed(&self, rels: &BTreeSet<Rel>) {
        let mut folders = BTreeSet::new();
        for rel in rels {
            if matches!(self.root.stat(self.ctx, rel), Err(FsError::NotFound)) {
                let target = Ref::new(self.root.source().clone(), rel.clone());
                self.history.hold(self.ctx, self.path, &target, None);
            }
            let mut above = Some(rel.clone());
            while let Some(folder) = above {
                above = folder.parent();
                folders.insert(folder);
            }
        }
        for folder in &folders {
            self.app(folder);
        }
    }

    /// Holds the own files of the app at `rel`, when an app is there.
    fn app(&self, rel: &Rel) {
        let Ok(folder) = catalog::folder(self.ctx, self.root, rel) else {
            return;
        };
        let Some(entry) = &folder.entry else {
            return;
        };
        let app = folder.resolved().rel();
        if let Ok(entry) = app.join_rel(entry) {
            self.file(&entry);
        }
        for name in [FILE, README] {
            if let Ok(file) = app.join(name) {
                self.file(&file);
            }
        }
        let Ok(schemas) = app.join(SCHEMAS) else {
            return;
        };
        let listed = self
            .root
            .open_dir(self.ctx, &schemas)
            .and_then(|dir| dir.files(self.ctx, as_usize::HISTORY_HELD_MAX_SCHEMAS, false));
        for file in listed.map(|(files, _)| files).unwrap_or_default() {
            if let Ok(file) = schemas.join(&file.name) {
                self.file(&file);
            }
        }
    }

    /// Holds the file at `rel` as it is now, or lets go of it where it is
    /// gone. What cannot be read, is not on this machine, is larger than a
    /// write may be, or is reached through a link is left as it was held.
    fn file(&self, rel: &Rel) {
        let own = |found: &Ref| fold(found.rel().as_str()) == fold(rel.as_str());
        let source = self.root.source().clone();
        match store::read(self.ctx, self.root, rel, WRITE, &own) {
            Ok(read) => {
                self.history
                    .hold(self.ctx, self.path, &read.resolved, Some(&read.bytes));
            }
            Err(StoreError::Fs(FsError::NotFound)) => {
                self.history
                    .hold(self.ctx, self.path, &Ref::new(source, rel.clone()), None);
            }
            Err(_) => {}
        }
    }
}
