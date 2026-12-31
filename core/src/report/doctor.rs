//! `artidir doctor` (`spec/cli.md` §2.1): the machine as every artidir process
//! on it sees it — machine state, the sources it names, the watcher, and
//! the artidir skill where agents read skills — what a write left behind
//! in them, and the folders whose entry is a link the core does not
//! follow, which refuse the writes a grant outside apps makes. It writes
//! nothing: every folder is opened only to read,
//! and one that does not exist is reported, never made. The report is
//! path-free: a source is named by its id, a folder by its rel, and a place
//! agents read skills from by its name.

use super::{REPORT_VERSION, ReportIssue, Summary, Tool};
use crate::catalog;
use crate::ctx::Ctx;
use crate::fsroot::watcher::{self, SystemLimits};
use crate::fsroot::{EntryKind, Kind, Leftovers, Root};
use crate::limits::WATCH_MAX_PATHS;
use crate::limits::as_usize;
use crate::manifest::{DEFAULT_ENTRY, FILE as MANIFEST};
use crate::prefs::{self, StateFolder};
use crate::refs::{OwnRoot, Rel, SourceId};
use crate::rpc::{Placed, SOURCES, SourceConfig, SourcesFile, open_sources, rfc3339};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

/// Issue codes of `spec/cli.md` §2.1.
mod code {
    pub(super) const STATE_ABSENT: &str = "state_absent";
    pub(super) const STATE_UNOPENED: &str = "state_unopened";
    pub(super) const SOURCES_INVALID: &str = "sources_invalid";
    pub(super) const SOURCE_UNAVAILABLE: &str = "source_unavailable";
    pub(super) const SOURCE_OVERLAPS: &str = "source_overlaps";
    pub(super) const SOURCE_MACHINE_STATE: &str = "source_machine_state";
    pub(super) const TEMPORARY_LEFT: &str = "temporary_left";
    pub(super) const ENTRY_LINK: &str = "entry_link";
    pub(super) const SCAN_TRUNCATED: &str = "scan_truncated";
    pub(super) const WATCH_LIMIT_LOW: &str = "watch_limit_low";
    pub(super) const SKILL_STALE: &str = "skill_stale";
    pub(super) const SKILL_UNMANAGED: &str = "skill_unmanaged";
}

/// The places agents read skills from, below the home folder, by the name
/// the report gives each (`spec/cli.md` §2.1, §4): the Agent Skills
/// convention's, then Claude Code's.
const SKILL_PLACES: [(&str, &str); 2] =
    [("agents", ".agents/skills"), ("claude", ".claude/skills")];

/// artidir's skill in each place, and the marker that names it as
/// artidir's.
const SKILL: &str = "artidir";
const SKILL_MARKER: &str = "artidir-skill.json";

/// The marker of the skill this artidir carries, written by `cargo xtask gen`
/// from `.agents/skills/artidir` and put in the skill the bundle carries.
const BUNDLED_MARKER: &str = include_str!("doctor/skill.json");

/// What a marker says: the digest of the skill it lies in.
#[derive(Deserialize)]
struct Marker {
    digest: String,
}

/// The names the search marks a folder by, in any ASCII case: its entry
/// where its manifest names none, and the manifest that may name another.
/// Only such a folder can have an entry that is a link.
const ENTRY_MARKS: [&str; 2] = [DEFAULT_ENTRY, MANIFEST];

/// The hidden folder at the top of a source that the search enters: the
/// workspace's settings (`spec/refs-and-storage.md` §6), which a source
/// that was once the workspace keeps.
const SETTINGS: &str = ".artidir";

/// A path-free doctor report (`spec/schemas/doctor.v1.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Doctor {
    #[serde(rename = "reportVersion")]
    pub report_version: u32,
    pub tool: Tool,
    pub state: DoctorState,
    #[serde(rename = "workspaceChosen")]
    pub workspace_chosen: bool,
    pub sources: Vec<DoctorSource>,
    pub watch: Watching,
    pub skills: Vec<DoctorSkill>,
    pub issues: Vec<ReportIssue>,
    pub summary: Summary,
}

/// Machine state: whether its folder exists, and what writes left in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorState {
    pub present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temporary: Option<Vec<Temporary>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

/// One source, by its id, the earlier source it overlaps, if it does, and,
/// when it is available, what writes left in it and the folders whose
/// entry is a link the core does not follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorSource {
    pub id: String,
    pub kind: String,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlaps: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temporary: Option<Vec<Temporary>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    /// Each folder's rel, `.` for the top, in rel order, at most
    /// `EntryLinksMax`; none when there is none.
    #[serde(rename = "entryLinks", skip_serializing_if = "Option::is_none")]
    pub entry_links: Option<Vec<String>>,
    /// How many more there are than `entry_links` names; none when none.
    #[serde(rename = "entryLinksMore", skip_serializing_if = "Option::is_none")]
    pub entry_links_more: Option<u64>,
}

/// A place agents read skills from, by its name, and artidir's skill there:
/// `absent`, `current`, `stale`, or `unmanaged`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorSkill {
    pub place: String,
    pub state: String,
}

/// A temporary file or staged folder, by the folder that holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Temporary {
    pub folder: String,
    pub name: String,
    pub kind: String,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
}

/// How the core watches, and the limits that bound it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Watching {
    pub backend: String,
    pub recursive: bool,
    #[serde(rename = "maxPaths")]
    pub max_paths: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<WatchSystem>,
}

/// The kernel's limits per user, with inotify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WatchSystem {
    #[serde(rename = "maxUserWatches")]
    pub max_user_watches: u64,
    #[serde(rename = "maxUserInstances")]
    pub max_user_instances: u64,
}

/// Looks at the machine: `state` is machine state's folder, `workspace`
/// the default workspace folder, used when `sources.json` names none, and
/// `home` the folder the places agents read skills from are in. None needs
/// to exist, and none is made.
pub fn doctor(ctx: &Ctx, state: &Path, workspace: &Path, home: Option<&Path>) -> Doctor {
    let mut issues = Vec::new();
    // As a core's start judges it: where it does not open, the start
    // stops there, and nothing in it is looked at.
    let folder = prefs::state_folder(ctx, state);
    let unopened = matches!(folder, StateFolder::Unopened);
    let state_root = match folder {
        StateFolder::Opens(root) => Some(Arc::new(root)),
        StateFolder::Absent => {
            issues.push(issue(code::STATE_ABSENT, "advisory", "/state"));
            None
        }
        StateFolder::Unopened => {
            issues.push(foretold(
                code::STATE_UNOPENED,
                "error",
                "/state",
                prefs::STATE_HINT,
            ));
            None
        }
    };
    let file = match &state_root {
        None => None,
        Some(root) => match prefs::load::<SourcesFile>(ctx, root, SOURCES) {
            Ok(file) => file.map(|(file, _)| file),
            Err(_) => {
                issues.push(issue(code::SOURCES_INVALID, "warning", "/state"));
                None
            }
        },
    };
    let workspace_chosen = file.as_ref().is_some_and(|f| f.main.is_some());
    let state = match &state_root {
        None => DoctorState {
            present: unopened,
            temporary: None,
            truncated: None,
        },
        Some(root) => {
            let found = search(ctx, root, &[], &[]);
            issues.extend(leftover_issues(&found, "/state"));
            DoctorState {
                present: true,
                temporary: Some(temporaries(&found)),
                truncated: Some(found.truncated),
            }
        }
    };

    // The sources as every process's table judges them: one that overlaps
    // machine state or an earlier source is not available.
    let state_placed = state_root.clone().map(|root| Placed::new(ctx, root));
    let named: Vec<SourceConfig> = file
        .unwrap_or_default()
        .wanted(workspace)
        .into_iter()
        .map(|(id, root)| SourceConfig {
            id: id.to_string(),
            root,
        })
        .collect();
    let table = open_sources(ctx, named, &[], state_placed.as_ref()).unwrap_or_default();
    let mut sources = Vec::new();
    for (index, source) in table.iter().enumerate() {
        let at = format!("/sources/{index}");
        let kind = if source.id.is_main() {
            "main"
        } else {
            "mounted"
        };
        if source.machine_state {
            issues.push(issue(code::SOURCE_MACHINE_STATE, "warning", &at));
        } else if source.overlaps.is_some() {
            issues.push(issue(code::SOURCE_OVERLAPS, "warning", &at));
        } else if source.root.is_none() {
            issues.push(issue(code::SOURCE_UNAVAILABLE, "warning", &at));
        }
        let Some(root) = &source.root else {
            sources.push(DoctorSource {
                id: source.id.to_string(),
                kind: kind.to_owned(),
                available: false,
                overlaps: source.overlaps.as_ref().map(SourceId::to_string),
                temporary: None,
                truncated: None,
                entry_links: None,
                entry_links_more: None,
            });
            continue;
        };
        let found = search(ctx, root, &[SETTINGS], &ENTRY_MARKS);
        issues.extend(leftover_issues(&found, &at));
        let (links, more) = entry_links(ctx, root, &found);
        if !links.is_empty() {
            issues.push(issue(
                code::ENTRY_LINK,
                "warning",
                &format!("{at}/entryLinks"),
            ));
        }
        sources.push(DoctorSource {
            id: source.id.to_string(),
            kind: kind.to_owned(),
            available: true,
            overlaps: None,
            temporary: Some(temporaries(&found)),
            truncated: Some(found.truncated),
            entry_links: (!links.is_empty()).then_some(links),
            entry_links_more: (more > 0).then_some(more),
        });
    }

    let system = watcher::system_limits();
    let available = sources.iter().filter(|s| s.available).count();
    issues.extend(watch_issues(system, available));
    let watch = Watching {
        backend: if watcher::RECURSIVE {
            "fsevents"
        } else {
            "inotify"
        }
        .to_owned(),
        recursive: watcher::RECURSIVE,
        max_paths: WATCH_MAX_PATHS,
        system: system.map(|s| WatchSystem {
            max_user_watches: s.max_user_watches,
            max_user_instances: s.max_user_instances,
        }),
    };

    let mut skills = Vec::new();
    if let Some(home) = home {
        for (index, (place, folder)) in SKILL_PLACES.iter().enumerate() {
            let state = skill_state(ctx, &home.join(folder));
            let at = format!("/skills/{index}");
            match state {
                "stale" => issues.push(issue(code::SKILL_STALE, "warning", &at)),
                "unmanaged" => issues.push(issue(code::SKILL_UNMANAGED, "advisory", &at)),
                _ => {}
            }
            skills.push(DoctorSkill {
                place: (*place).to_owned(),
                state: state.to_owned(),
            });
        }
    }

    let mut summary = Summary::default();
    for issue in &issues {
        match issue.severity.as_str() {
            "error" => summary.errors += 1,
            "warning" => summary.warnings += 1,
            _ => summary.advisories += 1,
        }
    }
    Doctor {
        report_version: REPORT_VERSION,
        tool: Tool {
            name: "artidir".to_owned(),
            version: super::BUILD.version.to_owned(),
        },
        state,
        workspace_chosen,
        sources,
        watch,
        skills,
        issues,
        summary,
    }
}

/// artidir's skill in `folder`, a place agents read skills from: a link to
/// the skill in an app, or a copy. `absent` when nothing is named `artidir`
/// there, or a link that leads to no folder, as when its app was moved;
/// `unmanaged` for a file, or a folder without a marker that is a file of
/// its own; otherwise `current` when the marker records the skill this
/// artidir carries, and `stale` when it records another, or nothing
/// readable. The place's own link is followed; none inside the skill is.
fn skill_state(ctx: &Ctx, folder: &Path) -> &'static str {
    let max = as_usize::SCAN_MAX_ENTRIES;
    let Ok(root) = Root::open(ctx, SourceId::own(OwnRoot::Skills), folder) else {
        return "absent";
    };
    let Ok(listing) = root.list(ctx, &Rel::root(), max) else {
        return "absent";
    };
    let Some(entry) = listing.entries.iter().find(|e| e.name == SKILL) else {
        return "absent";
    };
    let skill = if entry.symlink {
        match Root::open(ctx, root.source().clone(), &folder.join(SKILL)) {
            Ok(skill) => skill,
            Err(_) => return "absent",
        }
    } else {
        match Rel::parse(SKILL).map(|rel| root.subroot(ctx, &rel, root.source().clone())) {
            Ok(Ok(skill)) if entry.kind == EntryKind::Folder => skill,
            _ => return "unmanaged",
        }
    };
    let marked = skill.list(ctx, &Rel::root(), max).is_ok_and(|inside| {
        inside
            .entries
            .iter()
            .any(|e| e.name == SKILL_MARKER && !e.symlink && e.kind == EntryKind::File)
    });
    if !marked {
        return "unmanaged";
    }
    let bundled = serde_json::from_str::<Marker>(BUNDLED_MARKER).map(|m| m.digest);
    match (prefs::load::<Marker>(ctx, &skill, SKILL_MARKER), bundled) {
        (Ok(Some((marker, _))), Ok(bundled)) if marker.digest == bundled => "current",
        _ => "stale",
    }
}

/// What writes left in `root`, within the scan bounds, and the folders
/// that hold an entry named as one of `marks`; a search that fails partway
/// reports nothing.
fn search(ctx: &Ctx, root: &Root, hidden: &[&str], marks: &[&str]) -> Leftovers {
    let max_depth = as_usize::SCAN_MAX_DEPTH;
    let max_entries = as_usize::SCAN_MAX_ENTRIES;
    root.leftovers(ctx, hidden, marks, max_depth, max_entries)
        .unwrap_or_else(|_| Leftovers {
            found: Vec::new(),
            truncated: true,
            marked: Vec::new(),
        })
}

/// The folders the search marked whose entry is a link the core does not
/// follow ([`catalog::entry_link`]), in rel order, at most `EntryLinksMax`,
/// and how many more there are. A hidden folder, where no app is, and a
/// folder that cannot be judged now are passed over.
fn entry_links(ctx: &Ctx, root: &Root, found: &Leftovers) -> (Vec<String>, u64) {
    let mut named = Vec::new();
    let mut more = 0u64;
    for folder in &found.marked {
        let rel = if folder == "." {
            Rel::root()
        } else if folder.split('/').any(|segment| segment.starts_with('.')) {
            continue;
        } else {
            match Rel::parse(folder) {
                Ok(rel) => rel,
                Err(_) => continue,
            }
        };
        if !catalog::entry_link(ctx, root, &rel).unwrap_or(false) {
            continue;
        }
        if named.len() < as_usize::ENTRY_LINKS_MAX {
            named.push(folder.clone());
        } else {
            more += 1;
        }
    }
    (named, more)
}

fn temporaries(found: &Leftovers) -> Vec<Temporary> {
    found
        .found
        .iter()
        .map(|l| Temporary {
            folder: l.folder.clone(),
            name: l.name.clone(),
            kind: match l.kind {
                Kind::File => "file",
                Kind::Folder => "folder",
            }
            .to_owned(),
            bytes: l.bytes,
            modified: l.modified.map(rfc3339),
        })
        .collect()
}

/// `temporary_left` and `scan_truncated` for the place at `at`.
fn leftover_issues(found: &Leftovers, at: &str) -> Vec<ReportIssue> {
    let mut issues = Vec::new();
    if !found.found.is_empty() {
        issues.push(issue(
            code::TEMPORARY_LEFT,
            "advisory",
            &format!("{at}/temporary"),
        ));
    }
    if found.truncated {
        issues.push(issue(code::SCAN_TRUNCATED, "advisory", at));
    }
    issues
}

/// `watch_limit_low` where the kernel allows fewer inotify watches than
/// `WatchMaxPaths`, or fewer instances than one per available source.
fn watch_issues(system: Option<SystemLimits>, available: usize) -> Vec<ReportIssue> {
    let Some(system) = system else {
        return Vec::new();
    };
    let mut issues = Vec::new();
    if system.max_user_watches < WATCH_MAX_PATHS {
        issues.push(issue(
            code::WATCH_LIMIT_LOW,
            "warning",
            "/watch/system/maxUserWatches",
        ));
    }
    if system.max_user_instances < u64::try_from(available).unwrap_or(u64::MAX) {
        issues.push(issue(
            code::WATCH_LIMIT_LOW,
            "warning",
            "/watch/system/maxUserInstances",
        ));
    }
    issues
}

fn issue(code: &str, severity: &str, at: &str) -> ReportIssue {
    ReportIssue {
        code: code.to_owned(),
        severity: severity.to_owned(),
        at: Some(at.to_owned()),
        url: None,
        hint: None,
    }
}

/// [`issue`], for one that says a start would stop: with the hint that
/// start's refusal gives.
fn foretold(code: &str, severity: &str, at: &str, hint: &str) -> ReportIssue {
    ReportIssue {
        hint: Some(hint.to_owned()),
        ..issue(code, severity, at)
    }
}

#[cfg(test)]
mod tests;
