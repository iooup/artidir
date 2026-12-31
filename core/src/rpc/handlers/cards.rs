//! Agent cards (`spec/format.md` §3.1, decision 33): the cards that fill an
//! app, for `artifact.inspect`, and `catalog.agents`, every card with what
//! the disk shows of what it fills (`spec/api.md` §3). A card grants
//! nothing, and nothing here runs or writes: it only reads, under the
//! caller's capability.

use super::catalog::{listable_roots, may_list};
use super::guest::data_state;
use super::{Result, allow, fs_error};
use crate::catalog::Item;
use crate::fsroot::{Bounds, EntryKind, FsError, Kind as FsKind, Root, Unlisted};
use crate::limits::as_usize;
use crate::manifest::{Agent, Expect, Place};
use crate::policy::{self, Op};
use crate::refs::{Ref, SourceId};
use crate::rpc::api::{
    AgentCard, AgentFill, AgentRun, AgentRunOutcome, AgentState, AgentStateState, AgentWhere,
    CatalogAgentsParams, CatalogAgentsResult, DataState,
};
use crate::rpc::codec::{parse_rfc3339, rfc3339};
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use crate::schema::Memo;
use crate::search::{self, Caller};
use crate::store::{self, Revision, StoreError};
use serde_json::value::RawValue;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// The agent folders the caller may list and read, in Ref order, and
/// whether the index stopped early or a source could not be read.
fn readable_cards(call: &Call<'_>) -> Result<(Vec<Item>, bool)> {
    let roots = listable_roots(call);
    let list = |item: &Item| may_list(call, &item.target) && may_list(call, &item.resolved);
    let read = |target: &Ref| policy::check(call.capability, Op::Read, target).is_ok();
    search::cards(
        call.ctx,
        &call.dispatcher.index,
        &roots,
        &Caller {
            may_list: &list,
            may_read: &read,
        },
    )
    .map_err(|e| fs_error(call, e, None, Op::List))
}

/// The card an indexed agent folder carries.
fn card(item: &Item) -> Option<&Agent> {
    item.manifest.as_ref()?.agent.as_ref()
}

/// `artifact.inspect`'s `agents` (`spec/api.md` §3): the agent folders the
/// caller may list and read whose card fills the app listed as `target`
/// and resolved as `resolved`, each with its `fills` narrowed to the Refs
/// within the app, compared by whole segments and exact bytes, at most
/// `ListPageMax`. A card grants nothing; this only shows it.
pub(super) fn cards_filling(
    call: &Call<'_>,
    target: &Ref,
    resolved: &Ref,
) -> Result<Vec<AgentCard>> {
    let (cards, _) = readable_cards(call)?;
    let within = |fill: &Ref| {
        [target, resolved]
            .iter()
            .any(|app| fill.source() == app.source() && fill.rel().is_within(app.rel()))
    };
    let max = as_usize::LIST_PAGE_MAX;
    Ok(cards
        .iter()
        .filter_map(|item| {
            let agent = card(item)?;
            let fills: Vec<String> = agent
                .fills
                .iter()
                .map(|fill| &fill.target)
                .filter(|fill| within(fill))
                .map(ToString::to_string)
                .collect();
            (!fills.is_empty()).then(|| AgentCard {
                expect: agent.expect.as_ref().map(|e| e.text.clone()),
                fills,
                name: item.name.clone(),
                r#ref: item.target.to_string(),
                runner: agent.runner.clone(),
                uses: agent.uses.clone(),
                r#where: agent.place.map(place),
            })
        })
        .take(max)
        .collect())
}

/// What the disk shows of one Ref a card fills.
struct Seen {
    fill: Ref,
    /// The expectation that holds it: its own, or the card's.
    expect: Option<Expect>,
    readable: bool,
    /// Nothing is at the fill, nor at the folder that would hold it.
    absent: bool,
    app: Option<Ref>,
    file: Option<Found>,
}

/// The file a fill is, or the newest below it.
struct Found {
    file: Ref,
    modified: Option<SystemTime>,
    revision: Option<String>,
    data: DataState,
}

/// `catalog.agents` (`spec/api.md` §3): every card the caller may read,
/// with what the disk shows of what it fills, and its state by the core's
/// clock.
pub(super) fn catalog_agents(call: &Call<'_>) -> Result<Box<RawValue>> {
    let _: CatalogAgentsParams = call.params()?;
    let (cards, mut truncated) = readable_cards(call)?;
    let max = as_usize::LIST_PAGE_MAX;
    truncated |= cards.len() > max;
    let mut memo = Memo::default();
    let mut seen = Vec::new();
    for item in cards.iter().take(max) {
        let Some(agent) = card(item) else {
            continue;
        };
        let fills = agent
            .fills
            .iter()
            .map(|fill| {
                let mut seen = observe(call, &fill.target, &mut memo, &mut truncated)?;
                if seen.readable {
                    seen.expect = fill.expect(agent).cloned();
                }
                Ok(seen)
            })
            .collect::<Result<Vec<Seen>>>()?;
        let runs = runs(call, &item.target, &mut truncated)?;
        seen.push((item, agent, fills, runs));
    }
    let files: Vec<Ref> = seen
        .iter()
        .flat_map(|(_, _, fills, _)| fills.iter().filter_map(|s| s.file.as_ref()))
        .map(|found| found.file.clone())
        .collect();
    let root_of = |id: &SourceId| -> Option<PathBuf> {
        call.source(id)
            .filter(|s| s.root.is_some())
            .map(|s| s.path.clone())
    };
    // Who wrote each is information from history, at best: when history
    // cannot be read, every agent still shows, and no fill names a writer.
    let changes = match &call.dispatcher.history {
        Some(history) => match history.latest_changes(call.ctx, &files, &root_of) {
            Ok(changes) => changes,
            Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
            Err(_) => Default::default(),
        },
        None => Default::default(),
    };
    let now = call.dispatcher.now();
    let agents = seen
        .into_iter()
        .map(|(item, agent, fills, runs)| {
            let last_write = fills.iter().filter_map(|s| s.file.as_ref()?.modified).max();
            let state = fills
                .iter()
                .all(|s| s.readable)
                .then(|| state(&fills, &runs, now));
            let face = item.manifest.as_ref();
            AgentState {
                accent: face.and_then(|m| m.accent.clone()),
                desc: face.and_then(|m| m.desc.clone()),
                expect: agent.expect.as_ref().map(|e| e.text.clone()),
                fills: fills
                    .into_iter()
                    .map(|s| {
                        let writer = s.file.as_ref().and_then(|found| {
                            let (actor, after) = changes.get(&found.file)?;
                            let left = after.as_ref().map(ToString::to_string);
                            (left.is_some() && left == found.revision).then_some(*actor)
                        });
                        AgentFill {
                            absent: s.absent.then_some(true),
                            app: s.app.as_ref().map(ToString::to_string),
                            data: s.file.as_ref().map(|found| found.data),
                            expect: s.expect.as_ref().map(|e| e.text.clone()),
                            file: s.file.as_ref().map(|found| found.file.to_string()),
                            late: late(&s, now),
                            modified: s.file.as_ref().and_then(|f| f.modified).map(rfc3339),
                            readable: s.readable,
                            r#ref: s.fill.to_string(),
                            writer,
                        }
                    })
                    .collect(),
                icon: face.and_then(|m| m.icon.clone()),
                last_write: last_write.map(rfc3339),
                name: item.name.clone(),
                r#ref: item.target.to_string(),
                runner: agent.runner.clone(),
                runs: (!runs.is_empty()).then_some(runs),
                state,
                uses: agent.uses.clone(),
                r#where: agent.place.map(place),
            }
        })
        .collect();
    reply(&CatalogAgentsResult { agents, truncated })
}

/// What the caller may see of `fill`: nothing more than its Ref unless it
/// may read both the Ref and what it reaches.
fn observe(call: &Call<'_>, fill: &Ref, memo: &mut Memo, truncated: &mut bool) -> Result<Seen> {
    let mut seen = Seen {
        fill: fill.clone(),
        expect: None,
        readable: false,
        absent: false,
        app: None,
        file: None,
    };
    if policy::check(call.capability, Op::Read, fill).is_err() {
        return Ok(seen);
    }
    let Some(root) = call.source(fill.source()).and_then(|s| s.root.clone()) else {
        seen.readable = true;
        return Ok(seen);
    };
    let meta = match root.stat(call.ctx, fill.rel()) {
        Ok(meta) => meta,
        Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
        Err(error) => {
            seen.readable = true;
            seen.app = innermost_app(call, &root, fill, memo)?;
            seen.absent = matches!(error, FsError::NotFound) && folder_gone(call, &root, fill)?;
            return Ok(seen);
        }
    };
    if policy::check(call.capability, Op::Read, &meta.resolved).is_err() {
        return Ok(seen);
    }
    seen.readable = true;
    seen.app = innermost_app(call, &root, fill, memo)?;
    let newest = match meta.kind {
        FsKind::File => Some((meta.resolved, meta.modified)),
        FsKind::Folder => newest_below(call, &root, &meta.resolved, truncated)?,
    };
    seen.file = newest
        .map(|(file, modified)| {
            let (revision, data) =
                data_state(call, &root, None, &file, &allow(call, Op::Read), memo)?;
            Ok::<Found, RpcError>(Found {
                file,
                modified,
                revision,
                data,
            })
        })
        .transpose()?;
    Ok(seen)
}

/// Whether the folder that would hold `fill`, which names nothing, names
/// nothing too, as when its app was deleted or moved: nothing can be
/// written there without making that folder first, which `put` never does.
/// Said only to a caller that may read that folder.
fn folder_gone(call: &Call<'_>, root: &Root, fill: &Ref) -> Result<bool> {
    let Some(parent) = fill.rel().parent() else {
        return Ok(false);
    };
    let folder = Ref::new(fill.source().clone(), parent);
    if policy::check(call.capability, Op::Read, &folder).is_err() {
        return Ok(false);
    }
    match root.stat(call.ctx, folder.rel()) {
        Ok(_) => Ok(false),
        Err(FsError::Stopped(stop)) => Err(RpcError::stopped(stop)),
        Err(error) => Ok(matches!(error, FsError::NotFound)),
    }
}

/// The innermost app that is `target` or holds it, by what `memo` knows.
fn innermost_app(
    call: &Call<'_>,
    root: &Root,
    target: &Ref,
    memo: &mut Memo,
) -> Result<Option<Ref>> {
    let mut rel = Some(target.rel().clone());
    while let Some(here) = rel.filter(|r| !r.is_root()) {
        match memo.app(call.ctx, root, &here) {
            Ok(Some(_)) => return Ok(Some(Ref::new(target.source().clone(), here))),
            Ok(None) => {}
            Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
            Err(_) => {}
        }
        rel = here.parent();
    }
    Ok(None)
}

/// The most recently modified regular file the caller may read below the
/// folder `folder` (resolved), never through a symlink, within the walk's
/// bounds (`ScanMaxEntries` entries and `ScanMaxDepth` folders deep);
/// `truncated` is set when the walk stops early. Ties go to the greater
/// Ref, so the answer does not depend on listing order.
fn newest_below(
    call: &Call<'_>,
    root: &Arc<Root>,
    folder: &Ref,
    truncated: &mut bool,
) -> Result<Option<(Ref, Option<SystemTime>)>> {
    let mut newest: Option<(Ref, Option<SystemTime>)> = None;
    let mut walk = root.walk(call.ctx, folder.rel(), Bounds::scan(), &|_| true);
    while let Some(reached) = walk.next() {
        let listing = match reached.listing {
            Ok(listing) => listing,
            Err(Unlisted::Failed(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
            Err(_) => continue,
        };
        for listed in listing.entries.iter().filter(|l| l.kind == EntryKind::File) {
            let Ok(file) = listing.resolved.join(&listed.name) else {
                continue;
            };
            if policy::check(call.capability, Op::Read, &file).is_err() {
                continue;
            }
            let newer = match &newest {
                None => true,
                Some((best, time)) => (listed.modified, &file) > (*time, best),
            };
            if newer {
                newest = Some((file, listed.modified));
            }
        }
    }
    *truncated |= walk.truncated();
    Ok(newest)
}

/// A card's state (`spec/api.md` §3): the first that holds of invalid
/// data, failed, not seen, on request, on time, and late. Each fill is held
/// to its own expectation, so one that stopped is not hidden by one still
/// written.
fn state(fills: &[Seen], runs: &[AgentRun], now: SystemTime) -> AgentStateState {
    let found: Vec<&Found> = fills.iter().filter_map(|s| s.file.as_ref()).collect();
    if found
        .iter()
        .any(|f| matches!(f.data, DataState::InvalidJson | DataState::SchemaMismatch))
    {
        return AgentStateState::InvalidData;
    }
    let newest = runs.iter().find(|run| run.valid);
    if newest.is_some_and(|run| run.outcome != Some(AgentRunOutcome::Ok)) {
        return AgentStateState::Failed;
    }
    if found.is_empty() {
        return AgentStateState::NotSeen;
    }
    if fills.iter().all(|s| s.expect.is_none()) {
        return AgentStateState::OnRequest;
    }
    if fills.iter().any(|s| late(s, now) == Some(true)) {
        AgentStateState::Late
    } else {
        AgentStateState::OnTime
    }
}

/// Whether a fill's file is older than the expectation that holds it, by
/// the core's clock; a time in the future counts as now, and a file without
/// a time is late. None for a fill without a file or an expectation.
fn late(seen: &Seen, now: SystemTime) -> Option<bool> {
    let expect = seen.expect.as_ref()?;
    let found = seen.file.as_ref()?;
    let allowed = Duration::from_secs(u64::from(expect.minutes) * 60);
    Some(match found.modified {
        Some(time) => now.duration_since(time).is_ok_and(|age| age > allowed),
        None => true,
    })
}

/// The newest run records in `runs/` directly inside the agent folder
/// `folder` (`spec/format.md` §3.2): the regular files the caller may read
/// whose names begin with a start in UTC, the newest `AgentRunsRead` by
/// name, newest first. Nothing when the folder is absent or unreadable;
/// `truncated` is set when its listing stopped early.
fn runs(call: &Call<'_>, folder: &Ref, truncated: &mut bool) -> Result<Vec<AgentRun>> {
    let Ok(rel) = folder.rel().join("runs") else {
        return Ok(Vec::new());
    };
    let Some(root) = call.source(folder.source()).and_then(|s| s.root.clone()) else {
        return Ok(Vec::new());
    };
    let max_entries = as_usize::SCAN_MAX_ENTRIES;
    let listing = match root.list(call.ctx, &rel, max_entries) {
        Ok(listing) => listing,
        Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
        Err(_) => return Ok(Vec::new()),
    };
    if policy::check(call.capability, Op::List, &listing.resolved).is_err() {
        return Ok(Vec::new());
    }
    *truncated |= listing.truncated;
    let mut names: Vec<&str> = listing
        .entries
        .iter()
        .filter(|l| !l.symlink && l.kind == EntryKind::File && is_record_name(&l.name))
        .map(|l| l.name.as_str())
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    let mut runs = Vec::new();
    for name in names {
        if runs.len() >= as_usize::AGENT_RUNS_READ {
            break;
        }
        let Ok(file) = listing.resolved.join(name) else {
            continue;
        };
        if policy::check(call.capability, Op::Read, &file).is_err() {
            continue;
        }
        let read = match store::read(
            call.ctx,
            &root,
            file.rel(),
            crate::limits::AGENT_RUN,
            &|_| true,
        ) {
            Ok(read) => Some(read.bytes),
            Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
            Err(_) => None,
        };
        runs.push(read.and_then(|bytes| record(&bytes)).map_or_else(
            || AgentRun {
                end: None,
                job: None,
                note: None,
                outcome: None,
                r#ref: file.to_string(),
                start: None,
                valid: false,
            },
            |mut run| {
                run.r#ref = file.to_string();
                run
            },
        ));
    }
    Ok(runs)
}

/// Whether `name` names a run record: a start in UTC, `YYYYMMDDTHHMMSSZ`,
/// then anything, then `.json`.
fn is_record_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 21
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'T'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'Z'
        && name.ends_with(".json")
}

/// A valid run record's fields (`spec/format.md` §3.2), its Ref left for
/// the caller; none when the bytes are not a valid record.
fn record(bytes: &[u8]) -> Option<AgentRun> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let record = value.as_object()?;
    let text = |key: &str, max_chars: usize| -> Option<Option<String>> {
        match record.get(key) {
            None => Some(None),
            Some(value) => {
                let text = value.as_str()?;
                (text.chars().count() <= max_chars).then(|| Some(text.to_owned()))
            }
        }
    };
    if record.get("version")?.as_u64()? != 1 {
        return None;
    }
    let start = record.get("start")?.as_str()?;
    let end = record.get("end")?.as_str()?;
    if parse_rfc3339(end)? < parse_rfc3339(start)? {
        return None;
    }
    let outcome = match record.get("outcome")?.as_str()? {
        "ok" => AgentRunOutcome::Ok,
        "failed" => AgentRunOutcome::Failed,
        "interrupted" => AgentRunOutcome::Interrupted,
        _ => return None,
    };
    let job = text("job", 64)?;
    let note = text("note", 500)?;
    if let Some(steps) = record.get("steps") {
        let steps = steps.as_array().filter(|steps| steps.len() <= 64)?;
        for step in steps {
            let step = step.as_object()?;
            let named = step.get("step")?.as_str()?;
            step.get("ok")?.as_bool()?;
            let note = step
                .get("note")
                .map(|note| note.as_str().map(|n| n.chars().count()));
            if named.chars().count() > 200
                || matches!(note, Some(None))
                || note.flatten() > Some(500)
            {
                return None;
            }
        }
    }
    if let Some(wrote) = record.get("wrote") {
        let wrote = wrote.as_array().filter(|wrote| wrote.len() <= 32)?;
        for item in wrote {
            let item = item.as_object()?;
            Ref::parse(item.get("ref")?.as_str()?).ok()?;
            Revision::parse(item.get("revision")?.as_str()?)?;
        }
    }
    Some(AgentRun {
        end: Some(end.to_owned()),
        job,
        note,
        outcome: Some(outcome),
        r#ref: String::new(),
        start: Some(start.to_owned()),
        valid: true,
    })
}

fn place(place: Place) -> AgentWhere {
    match place {
        Place::ThisMac => AgentWhere::ThisMac,
        Place::Cloud => AgentWhere::Cloud,
        Place::Provider => AgentWhere::Provider,
    }
}

#[cfg(test)]
mod tests {
    use super::record;
    use std::path::Path;

    /// The run record examples (`spec/examples/runs/`) read as their names
    /// say: each `valid-*` as a valid record, each `invalid-*` as one
    /// artidir cannot read, whether the schema or only the prose refuses it.
    #[test]
    fn every_run_record_example_reads_as_its_name_says() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/examples/runs");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".json"))
            .collect();
        names.sort();
        assert!(names.len() >= 6, "{names:?}");
        for name in names {
            let read = record(&std::fs::read(dir.join(&name)).unwrap());
            if name.starts_with("valid-") {
                assert!(read.is_some_and(|run| run.valid), "{name}");
            } else {
                assert!(name.starts_with("invalid-"), "{name}");
                assert!(read.is_none(), "{name}");
            }
        }
    }
}
