//! `core/seed`: the workspace's seed (`spec/refs-and-storage.md` §7) — the
//! `examples/` tree but its `README.md`, embedded as it is (a test fails
//! when the two differ), published into the workspace folder when the user
//! chooses it and topped up each time the desktop's core helper starts.
//!
//! Each seed is one path of the workspace — a file at its root such as
//! `AGENTS.md`, a folder at its root such as `notes`, or one app in `apps/`
//! — published whole with a no-replace rename, so nothing is ever written
//! over or merged into. Whatever already has a seed's path stays as it is.
//! `seeds.json` in machine state records, for each workspace folder, the
//! seeds handled there, each only once it is published (marker last); a
//! recorded seed is never written again, so one the user deleted stays
//! deleted. A `seeds.json` that cannot be read or does not parse seeds
//! nothing, is never overwritten, and blocks nothing else. Seeding acts as
//! the shell on `main` alone and writes no history: it replaces nothing,
//! and `seeds.json` is its record.

use crate::ctx::Ctx;
use crate::fsroot::{FsError, Root};
use crate::policy::{self, Capability, Makes};
use crate::prefs::{self, SettingsError};
use crate::refs::{Ref, Rel, SourceId};
use crate::store::{self, NoHistory, Stage, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// `seeds.json` in machine state (`spec/refs-and-storage.md` §6).
pub(crate) const SEEDS_FILE: &str = "seeds.json";

/// One seed: the path it takes in the workspace, and its files by their
/// rel in the workspace — the path itself for a file, below it for a
/// folder.
pub(crate) struct Seed {
    pub(crate) rel: &'static str,
    pub(crate) files: &'static [(&'static str, &'static [u8])],
}

impl Seed {
    /// A file seed's bytes; none for a folder.
    fn file(&self) -> Option<&'static [u8]> {
        match self.files {
            [(rel, bytes)] if *rel == self.rel => Some(bytes),
            _ => None,
        }
    }
}

/// A seed from `examples/`: `seed!("AGENTS.md")` is a file at the
/// workspace's root, and `seed!("apps/tasks": "app.html", …)` a folder
/// with the files listed by their rel inside it.
macro_rules! seed {
    ($rel:literal) => {
        Seed {
            rel: $rel,
            files: &[($rel, include_bytes!(concat!("../../examples/", $rel)))],
        }
    };
    ($rel:literal: $($file:literal),+ $(,)?) => {
        Seed {
            rel: $rel,
            files: &[$((
                concat!($rel, "/", $file),
                include_bytes!(concat!("../../examples/", $rel, "/", $file)),
            )),+],
        }
    };
}

/// The seed, in the order it is published.
pub(crate) const SEEDS: &[Seed] = &[
    seed!("AGENTS.md"),
    seed!(
        "apps/tasks": "README.md", "app.html", "arti.json", "data/board.json",
        "schemas/board.v1.json",
    ),
    seed!(
        "apps/budget": "README.md", "app.html", "arti.json", "data/budget.json",
        "data/months/2026-08.json", "data/months/2026-09.json", "data/suggestions/2026-09.json",
        "data/tile.json", "schemas/budget.v1.json", "schemas/month.v1.json",
        "schemas/suggestions.v1.json", "schemas/tile.v1.json",
    ),
    seed!(
        "apps/morning-paper": "README.md", "app.html", "arti.json",
        "data/briefs/mgfz3k1c-7hq2vd.json", "data/issues/2026-10-06.json",
        "data/issues/2026-10-07.json", "data/issues/2026-10-08.json", "data/receipts.json",
        "data/requests.json", "data/saved.json", "data/settings.json", "data/status.json",
        "schemas/brief.v1.json", "schemas/issue.v1.json", "schemas/requests.v1.json",
        "schemas/saved.v1.json", "schemas/settings.v1.json", "schemas/status.v1.json",
    ),
    seed!(
        "apps/before-renewal": "README.md", "app.html", "arti.json", "data/decisions.json",
        "data/documents/ac-service.md", "data/documents/car-insurance.md",
        "data/documents/cloud.md", "data/documents/design-trial.md", "data/documents/domain.md",
        "data/documents/fridge.md", "data/documents/gym.md", "data/documents/laptop.md",
        "data/documents/lease.md", "data/documents/passport.md", "data/documents/phone.md",
        "data/items/car-insurance.json", "data/items/cloud.json", "data/items/design-trial.json",
        "data/items/domain.json", "data/items/fridge.json", "data/items/gym.json",
        "data/items/laptop.json", "data/items/lease.json", "data/items/passport.json",
        "data/items/phone.json", "data/status.json", "data/tile.json", "schemas/decisions.v1.json",
        "schemas/item.v1.json", "schemas/status.v1.json", "schemas/tile.v1.json",
    ),
    seed!(
        "apps/trade-cards": "README.md", "app.html", "arti.json", "data/days/2026-09-28.json",
        "data/days/2026-09-29.json", "data/days/2026-09-30.json", "data/days/2026-10-01.json",
        "data/settings.json", "schemas/day.v1.json", "schemas/settings.v1.json",
        "shots/2026-09-28-09.44.10.webp", "shots/2026-09-29-10.18.42.webp",
        "shots/2026-09-30-10.53.05.webp", "shots/2026-10-01-14.09.27.webp",
        "shots/2026-10-01-15.24.31.webp",
    ),
    seed!(
        "apps/track-notes": "README.md", "app.html", "arti.json", "data/review.json",
        "data/tile.json", "data/track.json", "schemas/review.v1.json", "schemas/tile.v1.json",
        "schemas/track.v1.json",
    ),
    seed!(
        "apps/artivaults": "README.md", "app.html", "arti.json", "data/agent/brief.json",
        "data/agent/tile.json", "data/screens/weekend-at-the-lake.html", "schemas/boards.v1.json",
        "schemas/brief.v1.json", "schemas/map.v1.json", "schemas/settings.v1.json",
        "schemas/tile.v1.json",
    ),
    seed!("notes": "weekend-trip.md", "welcome.md"),
    seed!("artifacts": "arti.json"),
];

/// `seeds.json`: for each workspace folder, the seeds handled there.
/// Members this version does not know are kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Seeds {
    #[serde(default = "one")]
    version: u32,
    #[serde(default)]
    workspaces: Vec<Seeded>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// The seeds handled in one workspace folder: published by artidir, or found
/// with their path taken, which artidir then leaves alone. Recorded whether
/// or not they are still there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Seeded {
    /// The folder's native path, as `sources.json` names it: machine-local,
    /// never sent.
    root: PathBuf,
    #[serde(default)]
    seeded: Vec<String>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

fn one() -> u32 {
    1
}

impl Default for Seeds {
    fn default() -> Seeds {
        Seeds {
            version: one(),
            workspaces: Vec::new(),
            other: Map::new(),
        }
    }
}

impl Seeds {
    fn recorded(&self, root: &Path) -> Option<&Seeded> {
        self.workspaces.iter().find(|w| w.root == root)
    }
}

/// What became of one seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    Published,
    /// Something had its path already, and stays as it is.
    Taken,
}

/// One seeding at a time in this process, so two never interleave their
/// records; another process meets the no-replace renames and the guarded
/// `seeds.json`.
static SEEDING: Mutex<()> = Mutex::new(());

/// Seeds the workspace folder `workspace`, whose native path is `path`,
/// with each of `seeds` not yet recorded for it in `state`'s `seeds.json`,
/// and records them once they are published or found taken. Returns the
/// rels published. A seed that fails is left unrecorded, for the next
/// time; a `seeds.json` that cannot be read or does not parse seeds
/// nothing.
pub(crate) fn seed(
    ctx: &Ctx,
    state: &Root,
    workspace: &Root,
    path: &Path,
    seeds: &[Seed],
) -> Vec<String> {
    let _one_at_a_time = SEEDING.lock().unwrap_or_else(PoisonError::into_inner);
    // Every seeding of the process waits on this lock: no check under it
    // reads the disk.
    let ctx = &ctx.unstanding();
    let recorded = match prefs::load::<Seeds>(ctx, state, SEEDS_FILE) {
        Ok(None) => Seeds::default(),
        Ok(Some((seeds, _))) if seeds.version == 1 => seeds,
        // Another version, a file that does not parse, or one that cannot
        // be read: nothing is seeded, and it is left as it is.
        Ok(Some(_)) | Err(_) => return Vec::new(),
    };
    let done: Vec<&str> = recorded
        .recorded(path)
        .map(|w| w.seeded.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let shell = Capability::shell([SourceId::main()]);
    let mut handled = Vec::new();
    let mut published = Vec::new();
    for seed in seeds.iter().filter(|s| !done.contains(&s.rel)) {
        // A seed that fails is left unrecorded, and tried again next time.
        if let Ok(placed) = place(ctx, workspace, &shell, seed) {
            handled.push(seed.rel.to_owned());
            if placed == Placed::Published {
                published.push(seed.rel.to_owned());
            }
        }
    }
    if !handled.is_empty() {
        // Marker last: only what is published, or was there, is recorded.
        let _ = record(ctx, state, path, &handled);
    }
    published
}

/// Adds `handled` to what `seeds.json` records for the folder at `path`.
fn record(ctx: &Ctx, state: &Root, path: &Path, handled: &[String]) -> Result<(), SettingsError> {
    prefs::update(ctx, state, SEEDS_FILE, |seeds: &mut Seeds| {
        if seeds.version != 1 {
            return;
        }
        let at = match seeds.workspaces.iter().position(|w| w.root == path) {
            Some(at) => at,
            None => {
                seeds.workspaces.push(Seeded {
                    root: path.to_path_buf(),
                    seeded: Vec::new(),
                    other: Map::new(),
                });
                seeds.workspaces.len() - 1
            }
        };
        if let Some(workspace) = seeds.workspaces.get_mut(at) {
            for rel in handled {
                if !workspace.seeded.contains(rel) {
                    workspace.seeded.push(rel.clone());
                }
            }
        }
    })
    .map(|_| ())
}

/// Publishes one seed as the shell of `main` may: a file with a no-clobber
/// create, a folder staged whole and published with a no-replace rename,
/// its parent folders made when absent (`apps`). Something at its path —
/// a file, a folder, a link — is `Taken`.
fn place(ctx: &Ctx, root: &Root, shell: &Capability, seed: &Seed) -> Result<Placed, StoreError> {
    let rel = Rel::parse(seed.rel).map_err(|_| StoreError::Forbidden)?;
    let (Some(parent), Some(name)) = (rel.parent(), rel.name()) else {
        return Err(StoreError::Forbidden);
    };
    let made = if seed.file().is_some() {
        Makes::Files
    } else {
        Makes::Folders
    };
    let may = |target: &Ref| policy::check_create(shell, target, made).is_ok();
    let folders = |target: &Ref| policy::check_create(shell, target, Makes::Folders).is_ok();
    if !may(&Ref::new(root.source().clone(), rel.clone())) {
        return Err(StoreError::Forbidden);
    }
    match root.stat(ctx, &rel) {
        // Nothing there, or a link to nothing, which the no-replace
        // publishing below still meets.
        Err(FsError::NotFound) => {}
        // Something is there, or a link that leaves the workspace.
        Ok(_) | Err(FsError::Forbidden) => return Ok(Placed::Taken),
        Err(error) => return Err(error.into()),
    }
    let mut above = Rel::root();
    for segment in parent.segments() {
        above = above.join(segment).map_err(|_| StoreError::Forbidden)?;
        store::ensure_folder(ctx, root, &above, &folders)?;
    }
    let written = match seed.file() {
        Some(bytes) => store::create(ctx, root, &rel, bytes, None, &may, &NoHistory).map(|_| ()),
        None => {
            let folder = root.open_dir(ctx, &parent)?;
            let mut stage = Stage::new(ctx, &folder)?;
            for (file, bytes) in seed.files {
                let inside = Rel::parse(file)
                    .ok()
                    .and_then(|f| f.below(&rel))
                    .ok_or(StoreError::Forbidden)?;
                stage.add(ctx, &inside, bytes)?;
            }
            stage.publish(ctx, [name.to_owned()], &may).map(|_| ())
        }
    };
    match written {
        Ok(()) => Ok(Placed::Published),
        Err(StoreError::Fs(FsError::Exists)) => Ok(Placed::Taken),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
