//! Filesystem events under one root (`spec/events.md` §1), for
//! `core/watch`. On macOS one recursive FSEvents stream covers the whole
//! root, and on Linux each folder asked for gets an inotify watch of its
//! own, both through `notify`. iOS has no FSEvents, and `notify`'s kqueue
//! names an entry it guesses, so there the core keeps a kqueue of its own,
//! a vnode for each folder asked for and for the files in it (`kqueue`).
//! Events leave as rels below the root: a path outside it is dropped, and
//! so are the core's own staging names and events that change nothing a
//! reader sees. On macOS a path a watched folder holds is looked at, and
//! reported only when what is there changed (`seen`), since FSEvents tells
//! a file's earlier changes with a later one; elsewhere, and for any other
//! path, opening, reading, and metadata change nothing.

use super::Root;
#[cfg(not(target_os = "ios"))]
use super::{FsError, STAGING_PREFIX, rel_below};
use crate::ctx::Ctx;
use crate::refs::Rel;
#[cfg(not(target_os = "ios"))]
use notify::event::{AccessKind, AccessMode, ModifyKind};
#[cfg(not(target_os = "ios"))]
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
#[cfg(not(target_os = "ios"))]
use std::collections::HashMap;
#[cfg(not(target_os = "ios"))]
use std::ffi::OsString;
#[cfg(not(target_os = "ios"))]
use std::io;
#[cfg(not(target_os = "ios"))]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(not(target_os = "ios"))]
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::time::SystemTime;

#[cfg(any(target_os = "ios", all(test, target_os = "macos")))]
mod kqueue;
#[cfg(target_os = "macos")]
mod seen;
#[cfg(any(target_os = "ios", target_os = "macos"))]
mod stamp;
#[cfg(target_os = "ios")]
pub(crate) use kqueue::KqueueWatcher as RootWatcher;
#[cfg(all(test, target_os = "macos"))]
pub(crate) use seen::Hold;

/// Whether one stream covers the whole root, so that a folder needs no
/// watch of its own.
pub(crate) const RECURSIVE: bool = cfg!(target_os = "macos");

/// The kernel's limits, per user, on what this backend asks of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SystemLimits {
    /// inotify watches: one for each folder watched on its own.
    pub(crate) max_user_watches: u64,
    /// inotify instances: one for each watched root in each process.
    pub(crate) max_user_instances: u64,
}

/// The kernel's limits on this backend's watches, where it has any: none
/// with FSEvents, whose one stream per source costs nothing per path; with
/// inotify, what `/proc/sys/fs/inotify` allows, when it can be read.
pub(crate) fn system_limits() -> Option<SystemLimits> {
    if RECURSIVE {
        return None;
    }
    let read = |name: &str| -> Option<u64> {
        std::fs::read_to_string(format!("/proc/sys/fs/inotify/{name}"))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    Some(SystemLimits {
        max_user_watches: read("max_user_watches")?,
        max_user_instances: read("max_user_instances")?,
    })
}

/// A folder as it was looked at before its watch began, outside the
/// watch's state, so that a large one holds up no other source's events:
/// on macOS its first watch takes it as seen (`seen`). The default is
/// none, and the watch looks at the folder itself, as a watcher started
/// again does; elsewhere it is always none.
#[derive(Default)]
pub(crate) struct Look {
    #[cfg(target_os = "macos")]
    listed: Option<seen::Listed>,
}

/// Each of the folders at `rels` under `root`, looked at now for its watch
/// (`RootWatcher::watch_folder`).
pub(crate) fn look(ctx: &Ctx, root: &Root, rels: &[Rel]) -> Vec<Look> {
    #[cfg(target_os = "macos")]
    {
        seen::Listed::folders(ctx, root, rels, SystemTime::now())
            .into_iter()
            .map(|listed| Look {
                listed: Some(listed),
            })
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (ctx, root);
        rels.iter().map(|_| Look::default()).collect()
    }
}

/// What the watcher of one root reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    /// These rels were created, removed, renamed, or written.
    Changed(Vec<Rel>),
    /// An event named these rels, and each holds what was last seen there
    /// (macOS): no subscriber is told, and the source's search still hears
    /// of them, which may have looked before. A kqueue compares before it
    /// reports.
    #[cfg_attr(target_os = "ios", expect(dead_code))]
    Same(Vec<Rel>),
    /// Events were lost: whatever is watched may have changed. A kqueue
    /// loses none: a vnode keeps what fired until it is read.
    #[cfg_attr(target_os = "ios", expect(dead_code))]
    Rescan,
    /// The watcher failed and may report nothing more.
    Failed(String),
}

/// What looks at files of a root's watched folders between events, outside
/// the watch's state.
#[cfg(target_os = "macos")]
pub(crate) struct Glance(Arc<seen::Seen>);

#[cfg(target_os = "macos")]
impl Glance {
    /// Which of `rels` changed since they were last seen; what they hold
    /// now is then taken as seen, so an event that tells it later tells
    /// nothing new.
    pub(crate) fn changed(&self, rels: Vec<Rel>) -> Vec<Rel> {
        self.0.changed_of(rels, SystemTime::now())
    }
}

/// The watcher of one root.
#[cfg(not(target_os = "ios"))]
pub(crate) struct RootWatcher {
    watcher: RecommendedWatcher,
    /// Folders watched on their own (Linux): each one's native path, and
    /// how many ask for it.
    folders: HashMap<Rel, (PathBuf, usize)>,
    /// What the folders asked for held when last looked at (macOS).
    #[cfg(target_os = "macos")]
    seen: Arc<seen::Seen>,
}

#[cfg(not(target_os = "ios"))]
impl RootWatcher {
    /// Starts watching the root at `root`, reporting to `sink` from the
    /// watcher's own thread. Dropping the watcher stops it.
    pub(crate) fn start(
        root: &Root,
        sink: impl Fn(Event) + Send + 'static,
    ) -> Result<RootWatcher, FsError> {
        let real = root.real_path()?;
        let base = real.clone();
        #[cfg(target_os = "macos")]
        let seen = Arc::new(seen::Seen::new(root.try_clone()?));
        #[cfg(target_os = "macos")]
        let judge = Arc::clone(&seen);
        let mut watcher = RecommendedWatcher::new(
            move |result| {
                #[cfg(target_os = "macos")]
                let event = judge.report(&base, result, SystemTime::now());
                #[cfg(not(target_os = "macos"))]
                let event = convert(&base, result, &|_| None);
                if let Some(event) = event {
                    sink(event);
                }
            },
            notify::Config::default(),
        )
        .map_err(watch_error)?;
        if RECURSIVE {
            watcher
                .watch(&native(real), RecursiveMode::Recursive)
                .map_err(watch_error)?;
        }
        Ok(RootWatcher {
            watcher,
            folders: HashMap::new(),
            #[cfg(target_os = "macos")]
            seen,
        })
    }

    /// Watches the folder at `rel`, not recursively, and returns its
    /// resolved rel, which `unwatch_folder` takes. The folder must exist
    /// inside the root; on macOS the root's stream already covers it, and
    /// what it holds, as `look` found it, is taken as seen, to tell what
    /// changed in it.
    pub(crate) fn watch_folder(
        &mut self,
        ctx: &Ctx,
        root: &Root,
        rel: &Rel,
        look: Look,
    ) -> Result<Rel, FsError> {
        let open = root.open_dir(ctx, rel)?;
        let resolved = open.resolved().rel().clone();
        #[cfg(target_os = "macos")]
        self.seen
            .watch(&resolved, &open, look.listed, SystemTime::now());
        #[cfg(not(target_os = "macos"))]
        let _ = &look;
        if RECURSIVE {
            return Ok(resolved);
        }
        if let Some((_, count)) = self.folders.get_mut(&resolved) {
            *count += 1;
            return Ok(resolved);
        }
        let path = native(open.real_path()?);
        self.watcher
            .watch(&path, RecursiveMode::NonRecursive)
            .map_err(watch_error)?;
        self.folders.insert(resolved.clone(), (path, 1));
        Ok(resolved)
    }

    /// What looks at files of its folders between events.
    #[cfg(target_os = "macos")]
    pub(crate) fn glance(&self) -> Glance {
        Glance(Arc::clone(&self.seen))
    }

    /// Stops one watch of the folder `watch_folder` returned.
    pub(crate) fn unwatch_folder(&mut self, resolved: &Rel) {
        #[cfg(target_os = "macos")]
        self.seen.unwatch(resolved);
        let Some((path, count)) = self.folders.get_mut(resolved) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            let _ = self.watcher.unwatch(path);
            self.folders.remove(resolved);
        }
    }
}

#[cfg(not(target_os = "ios"))]
fn native(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes))
}

#[cfg(not(target_os = "ios"))]
fn watch_error(error: notify::Error) -> FsError {
    match error.kind {
        notify::ErrorKind::PathNotFound => FsError::NotFound,
        notify::ErrorKind::Io(error) => error.into(),
        _ => FsError::Io(io::ErrorKind::Other),
    }
}

/// Whether an event only opens or reads: it changes nothing.
#[cfg(not(target_os = "ios"))]
fn reading(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Access(
            AccessKind::Any
                | AccessKind::Read
                | AccessKind::Open(_)
                | AccessKind::Other
                | AccessKind::Close(
                    AccessMode::Any | AccessMode::Read | AccessMode::Execute | AccessMode::Other
                )
        )
    )
}

/// An event of the watcher of the root at `base`, as this module reports
/// it, or none. `changed` says whether what a path holds changed since it
/// was last seen, where that is known: a path it knows is reported only
/// when it changed, whatever the event's kind; any other path, unless the
/// event changes only its metadata. An event that named paths, none of
/// them changed, is reported as such ([`Event::Same`]), unless it changes
/// only metadata. FSEvents, where alone a path is known, names one path an
/// event.
#[cfg(not(target_os = "ios"))]
fn convert(
    base: &[u8],
    result: notify::Result<notify::Event>,
    changed: &dyn Fn(&Rel) -> Option<bool>,
) -> Option<Event> {
    let event = match result {
        Ok(event) => event,
        Err(error) => return Some(Event::Failed(error.to_string())),
    };
    if event.need_rescan() {
        return Some(Event::Rescan);
    }
    if reading(&event.kind) {
        return None;
    }
    let metadata = matches!(event.kind, EventKind::Modify(ModifyKind::Metadata(_)));
    let rels: Vec<Rel> = event
        .paths
        .iter()
        .filter_map(|path| rel_below(base, path.as_os_str().as_bytes()))
        .filter(|rel| !rel.name().is_some_and(|n| n.starts_with(STAGING_PREFIX)))
        .collect();
    if rels.is_empty() {
        return None;
    }
    let (told, same): (Vec<Rel>, Vec<Rel>) = rels
        .into_iter()
        .partition(|rel| changed(rel).unwrap_or(!metadata));
    if !told.is_empty() {
        return Some(Event::Changed(told));
    }
    (!metadata).then_some(Event::Same(same))
}

#[cfg(test)]
#[cfg(not(target_os = "ios"))]
mod tests {
    use super::*;
    use notify::event::{CreateKind, DataChange, Flag, MetadataKind, RenameMode};

    fn event(kind: EventKind, paths: &[&str]) -> notify::Result<notify::Event> {
        let mut event = notify::Event::new(kind);
        for path in paths {
            event = event.add_path(PathBuf::from(path));
        }
        Ok(event)
    }

    /// What `convert` makes of an event where no path is known.
    fn convert_unknown(base: &[u8], result: notify::Result<notify::Event>) -> Option<Event> {
        convert(base, result, &|_| None)
    }

    fn rels(names: &[&str]) -> Option<Event> {
        Some(Event::Changed(
            names.iter().map(|n| Rel::parse(n).unwrap()).collect(),
        ))
    }

    #[test]
    fn events_become_rels_below_the_root_without_staging_names() {
        let base = b"/w/root";
        assert_eq!(
            convert_unknown(
                base,
                event(
                    EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
                    &[
                        "/w/root/data/.artidir-tmp-00000000000000aa",
                        "/w/root/data/board.json"
                    ]
                )
            ),
            rels(&["data/board.json"])
        );
        assert_eq!(
            convert_unknown(
                base,
                event(
                    EventKind::Create(CreateKind::File),
                    &["/w/rootless/x", "/elsewhere"]
                )
            ),
            None,
            "outside the root"
        );
        assert_eq!(
            convert_unknown(
                base,
                event(EventKind::Create(CreateKind::Folder), &["/w/root"])
            ),
            Some(Event::Changed(vec![Rel::root()]))
        );
    }

    #[test]
    fn reading_and_metadata_change_nothing_a_reader_sees() {
        let base = b"/w/root";
        for kind in [
            EventKind::Access(AccessKind::Open(AccessMode::Any)),
            EventKind::Access(AccessKind::Close(AccessMode::Read)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime)),
        ] {
            assert_eq!(
                convert_unknown(base, event(kind, &["/w/root/a.md"])),
                None,
                "{kind:?}"
            );
        }
        for kind in [
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            EventKind::Remove(notify::event::RemoveKind::File),
            EventKind::Any,
        ] {
            assert_eq!(
                convert_unknown(base, event(kind, &["/w/root/a.md"])),
                rels(&["a.md"]),
                "{kind:?}"
            );
        }
    }

    /// Where what a path holds is known, it decides, whatever the event's
    /// kind; an event that names only paths holding what was seen there
    /// says so, unless it was metadata.
    #[test]
    fn a_known_path_is_told_by_what_it_holds_not_by_the_events_kind() {
        let base = b"/w/root";
        let same = |_: &Rel| Some(false);
        let new = |_: &Rel| Some(true);
        for kind in [
            EventKind::Create(CreateKind::File),
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            EventKind::Remove(notify::event::RemoveKind::File),
        ] {
            assert_eq!(
                convert(base, event(kind, &["/w/root/a.md"]), &same),
                Some(Event::Same(vec![Rel::parse("a.md").unwrap()])),
                "{kind:?}"
            );
        }
        let metadata = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Extended));
        assert_eq!(
            convert(base, event(metadata, &["/w/root/a.md"]), &same),
            None
        );
        assert_eq!(
            convert(base, event(metadata, &["/w/root/a.md"]), &new),
            rels(&["a.md"])
        );
        let read = EventKind::Access(AccessKind::Close(AccessMode::Read));
        assert_eq!(convert(base, event(read, &["/w/root/a.md"]), &new), None);
    }

    #[test]
    fn lost_events_ask_for_a_rescan_and_errors_are_failures() {
        let rescan = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert_eq!(convert_unknown(b"/w", Ok(rescan)), Some(Event::Rescan));
        assert!(matches!(
            convert_unknown(b"/w", Err(notify::Error::generic("gone"))),
            Some(Event::Failed(_))
        ));
    }
}
