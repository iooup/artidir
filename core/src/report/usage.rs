//! `artidir usage` (`spec/cli.md` §2.3): how artidir was used on this
//! machine, from what machine state already keeps — the days of use in
//! `state.json` and the changes in history's activity log
//! (`spec/refs-and-storage.md` §6, §8). It reads those and nothing else: no
//! source is opened, nothing is written, and nothing leaves the machine. The
//! report is path-free: a place is named by its Ref.

use super::{REPORT_VERSION, Tool};
use crate::ctx::Ctx;
use crate::fsroot::Root;
use crate::history::{self, Changed};
use crate::policy::PrincipalKind;
use crate::prefs;
use crate::refs::{OwnRoot, Ref, Rel, SourceId};
use crate::rpc::{SOURCES, SourcesFile, day_text, days_of_use, parse_day, rfc3339};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::SystemTime;

/// An app is in daily use in a week it was used on this many days or more.
pub const DAILY_USE_DAYS: u32 = 4;

/// The weeks the report covers: the newest and the four before it, the
/// span `DaysMax` days of use reach.
const WEEKS: i64 = 5;

/// The folder an app's files are written in (`spec/format.md` §2).
const DATA: &str = "data";

/// A path-free usage report (`spec/schemas/usage.v1.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Usage {
    #[serde(rename = "reportVersion")]
    pub report_version: u32,
    pub tool: Tool,
    /// When the oldest change counted was made; none without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// When the report was made.
    pub to: String,
    pub writes: UsageDoors,
    pub weeks: Vec<UsageWeek>,
    pub places: Vec<UsagePlace>,
}

/// The changes counted, by the principal kind that made them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct UsageDoors {
    pub shell: u64,
    pub guest: u64,
    pub cli: u64,
    pub mcp: u64,
    pub device: u64,
}

/// One week, by its Monday: the places used in it, each with on how many
/// of its days, and the apps in daily use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageWeek {
    pub from: String,
    pub used: Vec<UsageUsed>,
    pub daily: Vec<String>,
}

/// A place used in a week, and on how many of its days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageUsed {
    #[serde(rename = "ref")]
    pub place: String,
    pub count: u32,
}

/// A place: an app, by its folder's Ref, or the top of a source, for what
/// is in it outside every app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsagePlace {
    #[serde(rename = "ref")]
    pub place: String,
    /// The days it was used, newest first.
    pub days: Vec<String>,
    /// The changes counted in it, and when the newest was made.
    pub writes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    pub writers: Vec<UsageWriter>,
}

/// Who changed a place: a principal kind, with history's `by` when it
/// keeps one: the name a `cli` or `mcp` writer declared, or the name the
/// user gave the device that wrote or opened the guest that wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageWriter {
    pub principal: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub writes: u64,
    pub last: String,
}

/// Why there is no report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageError {
    /// Machine state is there and its activity log could not be read.
    Unreadable,
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsageError::Unreadable => f.write_str("machine state's history could not be read"),
        }
    }
}

impl std::error::Error for UsageError {}

/// What one writer did in a place.
#[derive(Default)]
struct Wrote {
    writes: u64,
    last: Option<SystemTime>,
    /// The name of the newest write, as history keeps it: the name shown
    /// for every name of its key.
    by: Option<String>,
}

/// What a place gathers before it is reported.
#[derive(Default)]
struct Gathered {
    /// Days since 1970-01-01, each once.
    days: BTreeSet<i64>,
    /// Each writer, by its principal and its name's key
    /// (`history::name_key`), so names a reader cannot tell apart are one
    /// writer.
    writers: BTreeMap<(PrincipalKind, Option<String>), Wrote>,
}

/// Reports how artidir was used: `state` is machine state's folder,
/// `workspace` the default workspace folder, used when `sources.json`
/// names none, and `now` the time of the report. Neither folder needs to
/// exist, and neither is made; without machine state the report is empty.
pub fn usage(
    ctx: &Ctx,
    state: &Path,
    workspace: &Path,
    now: SystemTime,
) -> Result<Usage, UsageError> {
    let state_root = Root::open(ctx, SourceId::own(OwnRoot::State), state).ok();
    let (sources, days) = match &state_root {
        Some(root) => (
            prefs::load::<SourcesFile>(ctx, root, SOURCES)
                .ok()
                .flatten()
                .map(|(file, _)| file)
                .unwrap_or_default()
                .wanted(workspace),
            days_of_use(ctx, root),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let root_of = |id: &SourceId| {
        sources
            .iter()
            .find(|(source, _)| source == id)
            .map(|(_, path)| path.clone())
    };
    let changes = match &state_root {
        Some(root) => history::changes(ctx, root, &root_of).map_err(|_| UsageError::Unreadable)?,
        None => Vec::new(),
    };

    // The apps known: each shown on a day of use, and each a change was
    // made in the `data/` of.
    let mut places: BTreeMap<String, Gathered> = BTreeMap::new();
    for day in &days {
        let Some(count) = parse_day(&day.day) else {
            continue;
        };
        for used in &day.used {
            places.entry(used.clone()).or_default().days.insert(count);
        }
    }
    for change in &changes {
        if let Some(app) = app_above_data(&change.target) {
            places.entry(app).or_default();
        }
    }
    let apps: BTreeSet<String> = places.keys().filter(|p| !is_top(p)).cloned().collect();

    let mut doors = UsageDoors::default();
    let mut oldest: Option<SystemTime> = None;
    for change in &changes {
        match change.actor {
            PrincipalKind::Shell => doors.shell += 1,
            PrincipalKind::Guest => doors.guest += 1,
            PrincipalKind::Cli => doors.cli += 1,
            PrincipalKind::Mcp => doors.mcp += 1,
            PrincipalKind::Device => doors.device += 1,
        }
        oldest = Some(oldest.map_or(change.at, |at| at.min(change.at)));
        let wrote = places
            .entry(place_of(change, &apps))
            .or_default()
            .writers
            .entry((
                change.actor,
                change.by.as_deref().and_then(history::name_key),
            ))
            .or_default();
        wrote.writes += 1;
        // The newest change's name; of two at one moment, the greater, so
        // the order history is read in decides nothing.
        if wrote
            .last
            .is_none_or(|at| (change.at, &change.by) > (at, &wrote.by))
        {
            wrote.by.clone_from(&change.by);
        }
        wrote.last = Some(wrote.last.map_or(change.at, |at| at.max(change.at)));
    }

    let weeks = weeks(&places, now);
    let places = places
        .into_iter()
        .map(|(place, gathered)| {
            let mut writers: Vec<UsageWriter> = gathered
                .writers
                .iter()
                .filter_map(|((actor, _), wrote)| {
                    Some(UsageWriter {
                        principal: actor.as_str().to_owned(),
                        by: wrote.by.clone(),
                        writes: wrote.writes,
                        last: rfc3339(wrote.last?),
                    })
                })
                .collect();
            // Who wrote most first; the map's order, by principal and then
            // by the name's key, decides between equals.
            writers.sort_by_key(|w| std::cmp::Reverse(w.writes));
            let last = gathered.writers.values().filter_map(|w| w.last).max();
            UsagePlace {
                place,
                days: gathered.days.iter().rev().map(|d| day_text(*d)).collect(),
                writes: gathered.writers.values().map(|w| w.writes).sum(),
                last: last.map(rfc3339),
                writers,
            }
        })
        .collect();

    Ok(Usage {
        report_version: REPORT_VERSION,
        tool: Tool {
            name: "artidir".to_owned(),
            version: super::BUILD.version.to_owned(),
        },
        from: oldest.map(rfc3339),
        to: rfc3339(now),
        writes: doors,
        weeks,
        places,
    })
}

/// The newest week and the four before it, newest first, when any day of
/// use is recorded: the newest is the week of today by `now`, in UTC, or of
/// the newest day recorded when the user's calendar is a day ahead of it.
fn weeks(places: &BTreeMap<String, Gathered>, now: SystemTime) -> Vec<UsageWeek> {
    let Some(newest) = places.values().filter_map(|p| p.days.last()).max() else {
        return Vec::new();
    };
    let seconds = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let today = i64::try_from(seconds / 86_400).unwrap_or(i64::MAX);
    let newest_monday = monday(today.max(*newest));
    (0..WEEKS)
        .map(|back| {
            let from = newest_monday - 7 * back;
            let mut used: Vec<UsageUsed> = places
                .iter()
                .filter_map(|(place, gathered)| {
                    let count = gathered.days.range(from..from + 7).count();
                    (count > 0).then(|| UsageUsed {
                        place: place.clone(),
                        count: u32::try_from(count).unwrap_or(u32::MAX),
                    })
                })
                .collect();
            // Most days first; the map's order, by Ref, between equals.
            used.sort_by_key(|u| std::cmp::Reverse(u.count));
            let daily = used
                .iter()
                .filter(|u| u.count >= DAILY_USE_DAYS && !is_top(&u.place))
                .map(|u| u.place.clone())
                .collect();
            UsageWeek {
                from: day_text(from),
                used,
                daily,
            }
        })
        .collect()
}

/// The Monday of the week `day`, a count of days since 1970-01-01, is in;
/// that first day was a Thursday.
fn monday(day: i64) -> i64 {
    day - (day + 3).rem_euclid(7)
}

/// Whether `place` is the top of a source.
fn is_top(place: &str) -> bool {
    Ref::parse(place).is_ok_and(|r| r.rel().is_root())
}

/// The app a change in a `data/` folder was made in: the folder above the
/// first `data` in its path, where a guest and `artidir put` alone write
/// (`spec/capabilities.md` §3, §4); none for a path without one, or with it
/// at the top of its source.
fn app_above_data(target: &Ref) -> Option<String> {
    let segments: Vec<&str> = target.rel().segments().collect();
    let at = segments
        .iter()
        .position(|s| *s == DATA)
        .filter(|at| *at > 0)?;
    let app = Rel::parse(&segments[..at].join("/")).ok()?;
    Some(Ref::new(target.source().clone(), app).to_string())
}

/// The place a change counts in: the app whose `data/` it was made in, or
/// else the nearest app known above it, and otherwise the top of its
/// source.
fn place_of(change: &Changed, apps: &BTreeSet<String>) -> String {
    if let Some(app) = app_above_data(&change.target) {
        return app;
    }
    let source = change.target.source();
    let mut above = change.target.rel().parent();
    while let Some(folder) = above {
        if folder.is_root() {
            break;
        }
        let place = Ref::new(source.clone(), folder.clone()).to_string();
        if apps.contains(&place) {
            return place;
        }
        above = folder.parent();
    }
    Ref::new(source.clone(), Rel::root()).to_string()
}

#[cfg(test)]
mod tests;
