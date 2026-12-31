//! `core/catalog`: what a folder is — file, folder, or app — and the
//! manifest that says so (`spec/format.md` §1, §7).
//!
//! A folder is an app when it contains its entry: `app.html`, or the entry
//! its valid manifest names. Only the folder's own regular `arti.json` is
//! its manifest.
//!
//! Listings and scans describe each artifact as an [`Item`]: its kind, its
//! file kind, and its time — a file's own modification time, and a
//! folder's manifest's time when it has one, else the directory's, so a
//! data file never borrows its folder's date (`spec/api.md` §3). Scans are
//! bounded by `ScanMaxDepth` and `ScanMaxEntries` and never descend through
//! a symlink, so a link cannot make them loop.

use crate::ctx::{Ctx, Stop};
use crate::drawing::Part;
use crate::fsroot::{Bounds, EntryKind, FsError, Kind, Listed, OpenDir, Root, Unlisted};
use crate::manifest::{
    Agent, DATA, DATABASE_BESIDE, FILE, Inbox, Issue, Manifest, SQLITE_HEADER, State, Tile, code,
};
use crate::policy::{Walk, Walks};
use crate::refs::{Ref, Rel};
use crate::scope::fold;
use crate::store::{Revision, StoreError, read_bounded, read_prefix};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::SystemTime;

/// A folder's manifest as read from disk.
#[derive(Debug, Clone)]
pub(crate) struct Loaded {
    pub(crate) manifest: Manifest,
    /// The revision of the bytes read, when a file was there.
    pub(crate) revision: Option<Revision>,
    pub(crate) modified: Option<SystemTime>,
}

impl Loaded {
    fn of(manifest: Manifest) -> Loaded {
        Loaded {
            manifest,
            revision: None,
            modified: None,
        }
    }
}

/// Reads the manifest of the open folder `dir`. The manifest must be the
/// folder's own regular file: a symlink, a folder, or a special file named
/// `arti.json` makes it ignored, never followed. Absent when nothing is
/// there. Fails only when the file cannot be read now (not downloaded, the
/// request stopped, or an I/O error), which the caller reports.
pub(crate) fn load_manifest(ctx: &Ctx, dir: &OpenDir) -> Result<Loaded, FsError> {
    let open = match dir.open_file(ctx, FILE) {
        Ok(open) => open,
        Err(FsError::NotFound) => return Ok(Loaded::of(Manifest::absent())),
        Err(FsError::Forbidden | FsError::IsFolder | FsError::NotRegular) => {
            return Ok(Loaded::of(Manifest::ignored(Issue::error(
                code::JSON_INVALID,
                None,
            ))));
        }
        Err(error) => return Err(error),
    };
    let modified = open.meta.modified;
    match read_bounded(ctx, &open, crate::limits::MANIFEST) {
        Ok(bytes) => Ok(Loaded {
            revision: Some(Revision::of(&bytes)),
            manifest: Manifest::parse(&bytes),
            modified,
        }),
        Err(StoreError::TooLarge { .. }) => Ok(Loaded {
            modified,
            ..Loaded::of(Manifest::ignored(Issue::error(code::TOO_LARGE, None)))
        }),
        Err(StoreError::Fs(error)) => Err(error),
        Err(_) => Err(FsError::Io(std::io::ErrorKind::Other)),
    }
}

/// A folder, classified.
#[derive(Debug)]
pub(crate) struct Folder {
    pub(crate) dir: OpenDir,
    pub(crate) loaded: Loaded,
    /// The entry, relative to the folder, when the folder is an app.
    pub(crate) entry: Option<Rel>,
}

impl Folder {
    /// The folder actually opened, after in-root symlinks.
    pub(crate) fn resolved(&self) -> &Ref {
        self.dir.resolved()
    }

    pub(crate) fn is_app(&self) -> bool {
        self.entry.is_some()
    }

    pub(crate) fn manifest(&self) -> &Manifest {
        &self.loaded.manifest
    }
}

#[cfg(test)]
thread_local! {
    static CLASSIFIED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times this thread asked what a folder is.
#[cfg(test)]
pub(crate) fn classified() -> u64 {
    CLASSIFIED.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    static FORBIDDEN: std::cell::RefCell<Vec<Rel>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Makes this thread's classification of a folder meet `Forbidden` where
/// it opens `rel` or reads it as an entry, and nowhere else: what `fsroot`
/// answers for a link that leaves the source or loops, a name no Ref can
/// hold, and a file that each of its reopenings met replaced. A folder or
/// entry the system refuses to read answers `Denied`, which fails every
/// classification and needs no hook.
#[cfg(test)]
pub(crate) fn answer_forbidden(rel: Rel) {
    FORBIDDEN.with(|rels| *rels.borrow_mut() = vec![rel]);
}

/// Makes this thread's classification answer as the disk does again.
#[cfg(test)]
pub(crate) fn answer_as_the_disk() {
    FORBIDDEN.with(|rels| rels.borrow_mut().clear());
}

/// `Forbidden` where a test asked for it at `rel`.
fn answered(rel: &Rel) -> Result<(), FsError> {
    #[cfg(test)]
    if FORBIDDEN.with(|rels| rels.borrow().contains(rel)) {
        return Err(FsError::Forbidden);
    }
    let _ = rel;
    Ok(())
}

/// Opens and classifies the folder at `rel`. An entry that is missing, no
/// regular file, or one the core will not follow (`Forbidden`: a link that
/// leaves the source or loops, a name no Ref can hold, a file replaced at
/// each reopening) makes it no app; one the system refuses to read
/// (`Denied`) fails, as every other error does.
pub(crate) fn folder(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<Folder, FsError> {
    classify(ctx, root, rel, false)
}

/// [`folder`], as the walk at the write classifies it: an entry the core
/// will not follow (`Forbidden`) fails rather than makes the folder no
/// app, so that nothing takes for no app what could be one.
pub(crate) fn folder_judged(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<Folder, FsError> {
    classify(ctx, root, rel, true)
}

/// [`folder`]; where `strict`, an entry the core will not follow
/// (`Forbidden`) fails rather than makes the folder no app.
fn classify(ctx: &Ctx, root: &Root, rel: &Rel, strict: bool) -> Result<Folder, FsError> {
    #[cfg(test)]
    CLASSIFIED.with(|n| n.set(n.get() + 1));
    answered(rel)?;
    let dir = root.open_dir(ctx, rel)?;
    let loaded = load_manifest(ctx, &dir)?;
    let named = loaded.manifest.entry();
    let path = dir
        .resolved()
        .rel()
        .join_rel(&named)
        .map_err(|_| FsError::InvalidName)?;
    let entry = match answered(&path).and_then(|()| root.stat(ctx, &path)) {
        Ok(meta) if meta.kind == Kind::File => Some(named),
        Ok(_) => None,
        Err(FsError::Forbidden) if strict => return Err(FsError::Forbidden),
        Err(
            FsError::NotFound
            | FsError::Forbidden
            | FsError::IsFolder
            | FsError::NotAFolder
            | FsError::NotRegular,
        ) => None,
        Err(error) => return Err(error),
    };
    Ok(Folder { dir, loaded, entry })
}

/// An app whose `data/` holds a file; `folder` is the app as its finder
/// keeps it, opened ([`Folder`]) or met before ([`KnownApp`]).
#[derive(Debug)]
pub(crate) struct Owner<F = Folder> {
    /// The app folder, as the file's rel names it.
    pub(crate) app: Rel,
    pub(crate) folder: F,
    /// The file's rel below the app's `data/`.
    pub(crate) below: Rel,
}

/// The apps whose `data/` holds the file at `rel`, outermost first. A
/// folder counts as `data/` in any spelling a filesystem may treat as the
/// same, since the rules that follow narrow what may be written.
pub(crate) fn data_owners(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<Vec<Owner>, FsError> {
    owners_by(rel, |app| app_at(ctx, root, app))
}

/// [`data_owners`] for the rule that gives a page its list, where what
/// cannot be judged must never pass for no app: a folder on the way that
/// cannot be opened now, or whose entry the system refuses to read or the
/// core will not follow, fails. What [`data_owners`] gives every other
/// caller does not change.
pub(crate) fn data_owners_judged(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<Vec<Owner>, FsError> {
    owners_by(rel, |app| match classify(ctx, root, app, true) {
        Ok(folder) if folder.is_app() => Ok(Some(folder)),
        Ok(_) | Err(FsError::NotFound | FsError::NotAFolder) => Ok(None),
        Err(error) => Err(error),
    })
}

/// [`data_owners`], each app as `find` gives the folder that would be it:
/// none when that folder is not an app.
fn owners_by<F>(
    rel: &Rel,
    mut find: impl FnMut(&Rel) -> Result<Option<F>, FsError>,
) -> Result<Vec<Owner<F>>, FsError> {
    let segments: Vec<&str> = rel.segments().collect();
    let mut owners = Vec::new();
    let mut app = Rel::root();
    for (i, segment) in segments.iter().enumerate() {
        if i + 1 < segments.len()
            && fold(segment) == fold(DATA)
            && let Some(folder) = find(&app)?
        {
            let below = segments[i + 1..].join("/");
            let below = Rel::parse(&below).map_err(|_| FsError::InvalidName)?;
            owners.push(Owner {
                app: app.clone(),
                folder,
                below,
            });
        }
        app = app.join(segment).map_err(|_| FsError::InvalidName)?;
    }
    Ok(owners)
}

/// What the walk of [`walk_above`] finds of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Named {
    /// No folder at or above it names it as its entry.
    No,
    /// A folder at or above it names it as its entry.
    Entry,
    /// It lies in code: in a folder at or above it that holds code,
    /// outside that folder's `data/`; or that folder keeps it from every
    /// other app's page; or it is a database, which no page writes in.
    Code,
    /// The walk cannot tell: a folder on the way cannot be read, its
    /// manifest is there and not valid, so what it names cannot be read,
    /// its entry is one the core will not follow, or the entry one names
    /// is a link that reaches nothing, and could come to reach it.
    Unknown,
}

/// Whether a folder from the walk's `from` up to the source's top names
/// `file` as its entry — its manifest's, or `app.html` where it has none —
/// where that entry resolves and in any spelling a filesystem may treat as
/// the same, or, where the walk's `code`, holds it in code
/// ([`holds_code`]) outside its `data/` ([`below_data`]), or, where its
/// `page`, is an agent's folder or an app `file` speaks for
/// ([`Manifest::speaks_for_it`]), or `file` is a database
/// ([`of_a_database`]); or whether the walk cannot tell. A
/// request stopped on the way says so, and is never taken for a folder
/// that cannot be read.
pub(crate) fn walk_above(ctx: &Ctx, root: &Root, file: &Ref, walk: &Walk) -> Result<Named, Stop> {
    let unknown = |error: FsError| match error {
        FsError::Stopped(stop) => Err(stop),
        _ => Ok(Named::Unknown),
    };
    if walk.page {
        match of_a_database(ctx, root, file.rel()) {
            Ok(true) => return Ok(Named::Code),
            Ok(false) => {}
            Err(error) => return unknown(error),
        }
    }
    let wanted = fold(file.rel().as_str());
    let mut folder = Some(walk.from.clone());
    while let Some(rel) = folder {
        // Strict: an entry the core will not follow, which every other
        // rule takes for no app, is one the walk cannot tell.
        let found = match folder_judged(ctx, root, &rel) {
            Ok(found) => found,
            Err(FsError::NotFound | FsError::NotAFolder) => {
                folder = rel.parent();
                continue;
            }
            Err(error) => return unknown(error),
        };
        if found.manifest().state == State::Ignored {
            return Ok(Named::Unknown);
        }
        let Ok(entry) = found.resolved().rel().join_rel(&found.manifest().entry()) else {
            return Ok(Named::Unknown);
        };
        let (Some(parent), Some(name)) = (entry.parent(), entry.name()) else {
            return Ok(Named::Unknown);
        };
        match root.open_dir(ctx, &parent) {
            Ok(dir) => {
                let Ok(resolved) = dir.resolved().rel().join(name) else {
                    return Ok(Named::Unknown);
                };
                if fold(resolved.as_str()) == wanted {
                    return Ok(Named::Entry);
                }
                match dir.is_link(ctx, name) {
                    Ok(false) | Err(FsError::NotFound) => {}
                    Ok(true) => match root.stat(ctx, &resolved) {
                        Ok(_) => {}
                        Err(error) => return unknown(error),
                    },
                    Err(error) => return unknown(error),
                }
            }
            Err(FsError::NotFound | FsError::NotAFolder) => {
                if fold(entry.as_str()) == wanted {
                    return Ok(Named::Entry);
                }
            }
            Err(error) => return unknown(error),
        }
        if walk.code && holds_code(&found) {
            match below_data(ctx, root, file.rel(), &rel) {
                Ok(true) if walk.page && keeps_from_pages(&found, file.rel(), &rel) => {
                    return Ok(Named::Code);
                }
                Ok(true) => {}
                Ok(false) => return Ok(Named::Code),
                Err(error) => return unknown(error),
            }
        }
        folder = rel.parent();
    }
    Ok(Named::No)
}

/// Whether the entry the folder at `rel` names — its valid manifest's, or
/// `app.html` — is a link the core does not follow, or lies in a folder
/// that is one: one that leaves the source, loops, or reaches nothing
/// (`spec/cli.md` §2.1). Such a folder is no app to every reader, and
/// [`walk_above`] cannot tell what it names, so a write it judges is
/// refused in that folder and below it. A folder whose manifest is
/// ignored, which the walk cannot read either, is not one.
pub(crate) fn entry_link(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<bool, FsError> {
    let dir = root.open_dir(ctx, rel)?;
    let loaded = load_manifest(ctx, &dir)?;
    if loaded.manifest.state == State::Ignored {
        return Ok(false);
    }
    let Ok(entry) = dir.resolved().rel().join_rel(&loaded.manifest.entry()) else {
        return Ok(false);
    };
    let (Some(parent), Some(name)) = (entry.parent(), entry.name()) else {
        return Ok(false);
    };
    let parent = match root.open_dir(ctx, &parent) {
        Ok(parent) => parent,
        Err(FsError::Forbidden) => return Ok(true),
        Err(FsError::NotFound | FsError::NotAFolder) => return Ok(false),
        Err(error) => return Err(error),
    };
    match parent.is_link(ctx, name) {
        Ok(true) => {}
        Ok(false) | Err(FsError::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    }
    let resolved = parent
        .resolved()
        .rel()
        .join(name)
        .map_err(|_| FsError::InvalidName)?;
    match root.stat(ctx, &resolved) {
        Ok(_) => Ok(false),
        Err(FsError::Forbidden | FsError::NotFound) => Ok(true),
        Err(error) => Err(error),
    }
}

/// Whether `folder` holds code outside its `data/` that a grant kept out
/// of every app's code may not write in: an app, a folder with its entry;
/// or one whose valid manifest names an entry, there yet or not, or holds
/// an agent's card, whose instructions are code to the agent. A folder
/// whose valid manifest only names it runs nothing, as a folder with no
/// manifest runs nothing, and holds none.
pub(crate) fn holds_code(folder: &Folder) -> bool {
    let manifest = folder.manifest();
    folder.is_app()
        || (manifest.state == State::Valid
            && (manifest.entry.is_some() || manifest.agent.is_some()))
}

/// Whether `folder`, at `at`, keeps `file`, which lies in its `data/`,
/// from every other app's page: it is an agent's, or the file is one by
/// which the app asks or answers ([`Manifest::speaks_for_it`]).
fn keeps_from_pages(folder: &Folder, file: &Rel, at: &Rel) -> bool {
    let manifest = folder.manifest();
    let below = file.below(at).and_then(|reached| {
        reached
            .as_str()
            .split_once('/')
            .map(|(_, rel)| rel.to_owned())
    });
    (!folder.is_app() && manifest.agent.is_some())
        || below.is_none_or(|rel| manifest.speaks_for_it(&rel))
}

/// Whether the file at `rel` begins as a SQLite database does, or is one
/// SQLite keeps, or would look for, beside a file that does.
fn of_a_database(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<bool, FsError> {
    let begins = |rel: &Rel| {
        let most = SQLITE_HEADER.len() as u64;
        match read_prefix(ctx, root, rel, most, &|_| true) {
            Ok(head) => Ok(head == SQLITE_HEADER),
            Err(StoreError::Fs(FsError::NotFound | FsError::NotAFolder | FsError::NotRegular)) => {
                Ok(false)
            }
            Err(StoreError::Fs(error)) => Err(error),
            Err(_) => Err(FsError::Forbidden),
        }
    };
    if begins(rel)? {
        return Ok(true);
    }
    let path = rel.as_str();
    let beside = path
        .match_indices('-')
        .map(|(at, _)| path.split_at(at))
        .find(|(_, end)| DATABASE_BESIDE.contains(&fold(end).as_str()));
    match beside.map(|(database, _)| Rel::parse(database)) {
        Some(Ok(database)) => begins(&database),
        _ => Ok(false),
    }
}

/// Whether `file` lies below the `data/` folder of the folder `app`: its
/// first folder below `app` is named `data`, or is another spelling of it
/// that opens the same folder, by device and inode, as a volume that
/// folds case opens it. On a volume that tells case apart, `Data/` is
/// another folder, in the app's code. A spelling whose folder is not
/// there is not `data/`; one that cannot be read now fails.
fn below_data(ctx: &Ctx, root: &Root, file: &Rel, app: &Rel) -> Result<bool, FsError> {
    let Some(reached) = file.below(app) else {
        return Ok(false);
    };
    let mut segments = reached.segments();
    let (Some(first), Some(_)) = (segments.next(), segments.next()) else {
        return Ok(false);
    };
    if first == DATA {
        return Ok(true);
    }
    if fold(first) != fold(DATA) {
        return Ok(false);
    }
    let identity = |name: &str| -> Result<Option<(u64, u64)>, FsError> {
        let rel = app.join(name).map_err(|_| FsError::InvalidName)?;
        match root.open_dir(ctx, &rel) {
            Ok(dir) => Ok(Some(dir.identity())),
            Err(FsError::NotFound | FsError::NotAFolder) => Ok(None),
            Err(error) => Err(error),
        }
    };
    let Some(spelled) = identity(first)? else {
        return Ok(false);
    };
    Ok(identity(DATA)? == Some(spelled))
}

/// What `walks` find of the file `target`: `No` where a grant needs no
/// walk or one walk finds nothing; else, of what they found, a stop
/// before a walk that cannot tell, and that before a folder that names
/// it or an app whose code holds it. `Entry` where no grant allows it.
pub(crate) fn walks_find(
    ctx: &Ctx,
    root: &Root,
    target: &Ref,
    walks: &Walks,
) -> Result<Named, Stop> {
    let each = match walks {
        Walks::Denied => return Ok(Named::Entry),
        Walks::Free => return Ok(Named::No),
        Walks::Each(each) => each,
    };
    let mut found = Ok(Named::Entry);
    for walk in each {
        match walk_above(ctx, root, target, walk) {
            Ok(Named::No) => return Ok(Named::No),
            Err(stop) => found = Err(stop),
            Ok(Named::Unknown) if found.is_ok() => found = Ok(Named::Unknown),
            Ok(_) => {}
        }
    }
    found
}

/// The app at `rel`, opened and classified; none when no app is there.
fn app_at(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<Option<Folder>, FsError> {
    match folder(ctx, root, rel) {
        Ok(folder) if folder.is_app() => Ok(Some(folder)),
        Ok(_) | Err(FsError::NotFound | FsError::NotAFolder | FsError::Forbidden) => Ok(None),
        Err(error) => Err(error),
    }
}

/// An app as a request met it: where its folder resolved, and its
/// manifest. It keeps no folder open, since a request may meet many.
#[derive(Debug)]
pub(crate) struct KnownApp {
    resolved: Ref,
    manifest: Manifest,
    revision: Option<Revision>,
}

impl KnownApp {
    /// The folder actually opened, after in-root symlinks.
    pub(crate) fn resolved(&self) -> &Ref {
        &self.resolved
    }

    pub(crate) fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The revision of the manifest's bytes, when a file was read.
    pub(crate) fn revision(&self) -> Option<&Revision> {
        self.revision.as_ref()
    }
}

/// The apps one request has met, by the Ref that named each, for a request
/// that asks for the owners of many files: an app's folder is opened and
/// its manifest read once, and every file is judged by the app as it was
/// then. Only what was found is kept — an app, or that none is there; a
/// failure is asked again.
#[derive(Debug, Default)]
pub(crate) struct KnownApps {
    met: HashMap<Ref, Option<Rc<KnownApp>>>,
}

impl KnownApps {
    /// [`data_owners`], each app as this request first met it.
    pub(crate) fn data_owners(
        &mut self,
        ctx: &Ctx,
        root: &Root,
        rel: &Rel,
    ) -> Result<Vec<Owner<Rc<KnownApp>>>, FsError> {
        owners_by(rel, |app| self.at(ctx, root, app))
    }

    /// The app at `rel`, as this request first met it; none when no app is
    /// there.
    pub(crate) fn at(
        &mut self,
        ctx: &Ctx,
        root: &Root,
        rel: &Rel,
    ) -> Result<Option<Rc<KnownApp>>, FsError> {
        let named = Ref::new(root.source().clone(), rel.clone());
        if let Some(met) = self.met.get(&named) {
            return Ok(met.clone());
        }
        let met = app_at(ctx, root, rel)?.map(|folder| {
            Rc::new(KnownApp {
                resolved: folder.resolved().clone(),
                manifest: folder.loaded.manifest,
                revision: folder.loaded.revision,
            })
        });
        self.met.insert(named, met.clone());
        Ok(met)
    }
}

/// What an artifact is (`spec/format.md` §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactKind {
    File,
    Folder,
    App,
}

/// The viewer a file opens in, by its extension (`spec/rendering.md` §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    Markdown,
    Html,
    Image,
    Json,
    Text,
    Pdf,
    Other,
}

impl FileKind {
    /// The kind of a file named `name`; extensions compare in any case.
    pub(crate) fn of(name: &str) -> FileKind {
        let Some((_, extension)) = name.rsplit_once('.') else {
            return FileKind::Other;
        };
        match extension.to_ascii_lowercase().as_str() {
            "md" | "markdown" => FileKind::Markdown,
            "html" | "htm" => FileKind::Html,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" => FileKind::Image,
            "json" => FileKind::Json,
            "txt" | "csv" | "log" | "js" | "ts" | "jsx" | "tsx" | "css" | "go" | "py" | "yaml"
            | "yml" | "toml" => FileKind::Text,
            "pdf" => FileKind::Pdf,
            _ => FileKind::Other,
        }
    }

    /// Whether a content search reads files of this kind.
    pub(crate) fn is_searchable(self) -> bool {
        matches!(self, FileKind::Markdown | FileKind::Text | FileKind::Json)
    }
}

/// A folder's manifest as listings show it.
#[derive(Debug, Clone)]
pub(crate) struct Summary {
    pub(crate) state: State,
    pub(crate) icon: Option<String>,
    pub(crate) accent: Option<String>,
    /// The manifest's description: untrusted display text, which an agent's
    /// state shows (`spec/api.md` §3).
    pub(crate) desc: Option<String>,
    pub(crate) issues: Vec<Issue>,
    /// Untrusted text for search: the manifest's name, description, and
    /// tags.
    pub(crate) text: Vec<String>,
    /// A folder's agent card (`spec/format.md` §3.1); none on an app, where
    /// it is inert.
    pub(crate) agent: Option<Agent>,
    /// An app's tile (`spec/format.md` §3.4); none on a folder, where it
    /// is inert.
    pub(crate) tile: Option<Tile>,
    /// The parts of an app's own drawing (`spec/format.md` §3.10); none on
    /// a folder, where it is inert.
    pub(crate) drawing: Vec<Part>,
    /// Where an app takes text (`spec/format.md` §3.8); none on a folder,
    /// where it is inert.
    pub(crate) inbox: Option<Inbox>,
}

/// One artifact as listings, `catalog.apps`, and search show it.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// The Ref as listed.
    pub(crate) target: Ref,
    /// The Ref of what it reaches, after in-root symlinks.
    pub(crate) resolved: Ref,
    /// The manifest's name, or the file or folder name.
    pub(crate) name: String,
    pub(crate) kind: ArtifactKind,
    pub(crate) file_kind: Option<FileKind>,
    pub(crate) size: Option<u64>,
    pub(crate) modified: Option<SystemTime>,
    pub(crate) manifest: Option<Summary>,
}

/// Describes the entry `listed` of the folder whose listed Ref is `folder`
/// and whose resolved rel is `resolved_folder`. None for what no listing
/// shows: special files, symlinks that leave the root, and entries that
/// vanished meanwhile.
pub(crate) fn describe(
    ctx: &Ctx,
    root: &Root,
    folder: &Ref,
    resolved_folder: &Rel,
    listed: &Listed,
) -> Result<Option<Item>, FsError> {
    let (Ok(target), Ok(from_root)) = (
        folder.join(&listed.name),
        resolved_folder.join(&listed.name),
    ) else {
        return Ok(None);
    };
    match listed.kind {
        EntryKind::File => {
            let resolved = if listed.symlink {
                match root.stat(ctx, &from_root) {
                    Ok(meta) => meta.resolved,
                    Err(error) => return skip(error),
                }
            } else {
                Ref::new(folder.source().clone(), from_root)
            };
            Ok(Some(Item {
                target,
                resolved,
                name: listed.name.clone(),
                kind: ArtifactKind::File,
                file_kind: Some(FileKind::of(&listed.name)),
                size: Some(listed.size),
                modified: listed.modified,
                manifest: None,
            }))
        }
        EntryKind::Folder => match self::folder(ctx, root, &from_root) {
            Ok(classified) => Ok(Some(folder_item(target, &classified, listed.modified))),
            // A manifest not downloaded yet hides nothing: a plain folder.
            Err(FsError::NotDownloaded) => match root.stat(ctx, &from_root) {
                Ok(meta) => Ok(Some(Item {
                    name: listed.name.clone(),
                    target,
                    resolved: meta.resolved,
                    kind: ArtifactKind::Folder,
                    file_kind: None,
                    size: None,
                    modified: listed.modified,
                    manifest: None,
                })),
                Err(error) => skip(error),
            },
            Err(error) => skip(error),
        },
        EntryKind::Other | EntryKind::Forbidden => Ok(None),
    }
}

/// The folder at `rel`, no symlink, as [`scan`] describes it; none for the
/// source's top, which no listing shows, and where no folder is.
pub(crate) fn describe_folder(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<Option<Item>, FsError> {
    let (Some(parent), Some(name)) = (rel.parent(), rel.name()) else {
        return Ok(None);
    };
    let meta = match root.stat(ctx, rel) {
        Ok(meta) if meta.kind == Kind::Folder => meta,
        Ok(_) => return Ok(None),
        Err(error) => return skip(error),
    };
    let listed = Listed {
        name: name.to_owned(),
        kind: EntryKind::Folder,
        symlink: false,
        size: meta.size,
        modified: meta.modified,
    };
    let folder = Ref::new(root.source().clone(), parent.clone());
    describe(ctx, root, &folder, &parent, &listed)
}

/// An entry that vanished or cannot be named is left out; other failures
/// stop the listing.
fn skip(error: FsError) -> Result<Option<Item>, FsError> {
    match error {
        FsError::NotFound
        | FsError::Forbidden
        | FsError::NotAFolder
        | FsError::IsFolder
        | FsError::NotRegular
        | FsError::InvalidName => Ok(None),
        error => Err(error),
    }
}

/// The item of a classified folder listed as `target`, whose directory was
/// modified at `modified`.
pub(crate) fn folder_item(target: Ref, folder: &Folder, modified: Option<SystemTime>) -> Item {
    let manifest = folder.manifest();
    let valid = manifest.state == State::Valid;
    let mut text = Vec::new();
    if valid {
        text.extend(manifest.name.iter().cloned());
        text.extend(manifest.desc.iter().cloned());
        text.extend(manifest.tags.iter().cloned());
    }
    Item {
        name: manifest
            .name
            .clone()
            .filter(|_| valid)
            .or_else(|| target.rel().name().map(str::to_owned))
            .unwrap_or_else(|| target.source().to_string()),
        resolved: folder.resolved().clone(),
        target,
        kind: if folder.is_app() {
            ArtifactKind::App
        } else {
            ArtifactKind::Folder
        },
        file_kind: None,
        size: None,
        modified: folder.loaded.modified.or(modified),
        manifest: Some(Summary {
            state: manifest.state,
            icon: manifest.icon.clone(),
            accent: manifest.accent.clone(),
            desc: manifest.desc.clone().filter(|_| valid),
            issues: manifest.issues_for(folder.is_app()),
            text,
            agent: manifest.agent.clone().filter(|_| valid && !folder.is_app()),
            tile: manifest.tile.clone().filter(|_| valid && folder.is_app()),
            drawing: if valid && folder.is_app() {
                manifest.drawing.clone()
            } else {
                Vec::new()
            },
            inbox: manifest.inbox.clone().filter(|_| valid && folder.is_app()),
        }),
    }
}

/// A bounded scan of a source.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub(crate) items: Vec<Item>,
    /// Whether the scan stopped at `ScanMaxEntries` or `ScanMaxDepth`.
    pub(crate) truncated: bool,
    /// Whether a folder it listed holds a symlink, whose item says what is
    /// elsewhere, or that left out a name: one may be a symlink to nothing.
    pub(crate) links: bool,
}

/// Every artifact of the source at `root`, breadth first, within `bounds`.
/// Symlinks are described but never descended.
pub(crate) fn scan(ctx: &Ctx, root: &Root, bounds: Bounds) -> Result<Scan, FsError> {
    scan_below(ctx, root, &Rel::root(), bounds)
}

/// [`scan`], of what the folder at `start` holds alone.
pub(crate) fn scan_below(
    ctx: &Ctx,
    root: &Root,
    start: &Rel,
    bounds: Bounds,
) -> Result<Scan, FsError> {
    let mut out = Scan::default();
    let mut walk = root.walk(ctx, start, bounds, &|_| true).keeping_links();
    while let Some(reached) = walk.next() {
        let listing = match reached.listing {
            Ok(listing) => listing,
            Err(Unlisted::Failed(error @ (FsError::Stopped(_) | FsError::Unavailable))) => {
                return Err(error);
            }
            // A folder that vanished or cannot be read is left out.
            Err(_) => continue,
        };
        let folder = Ref::new(root.source().clone(), reached.rel);
        out.links |= listing.skipped > 0;
        for listed in &listing.entries {
            out.links |= listed.symlink;
            if let Some(item) = describe(ctx, root, &folder, listing.resolved.rel(), listed)? {
                out.items.push(item);
            }
        }
    }
    out.truncated = walk.truncated();
    Ok(out)
}

#[cfg(test)]
mod tests;
