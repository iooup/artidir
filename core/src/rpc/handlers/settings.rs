//! `access.get`, `access.set`, `prefs.get`, `prefs.set`, `state.get`,
//! `state.set`, `source.setMain`, `source.mount`, and `source.unmount`
//! (`spec/api.md` §3, `spec/refs-and-storage.md` §1, §6): the shell's
//! settings files. Each changes only through the digest-guarded replace,
//! and one that does not parse is never overwritten unless the caller names
//! its revision.

use super::Result;
use crate::ctx::Ctx;
use crate::fsroot::{FsError, Root};
use crate::limits;
use crate::policy::Op;
use crate::prefs::{self, CONSENTS, Consents, SettingsError};
use crate::refs::{OwnRoot, Ref, Rel, SourceId};
use crate::rpc::api::{
    AccessGetResult, AccessSetParams, AccessSetResult, AgentAccess, DevicesAddParams,
    DevicesAddResult, DevicesGetResult, DevicesRenewParams, DevicesRenewResult, DevicesSetParams,
    DevicesSetResult, JsonObject, PrefsGetResult, PrefsSetParams, PrefsSetResult, ShellState,
    ShellStateDay, ShellStateLayoutItem, ShellStateSeenItem, Source as SourceInfo,
    SourceMountParams, SourceMountResult, SourceSetMainParams, SourceSetMainResult,
    SourceUnmountParams, SourceUnmountResult, StateGetResult, StateSetParams, StateSetResult,
};
use crate::rpc::codec::{parse_day, parse_rfc3339};
use crate::rpc::devices::{DEVICES, Managed, device_name, forget_source, forget_writes};
use crate::rpc::dispatch::{Call, Overlap, SourcesError, reply, source_id_from};
use crate::rpc::error::{RpcError, Why};
use crate::store::{self, NoHistory, Revision, StoreError};
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::Path;

/// `agents.json` in machine state (`spec/mcp.md` §2).
pub(crate) const AGENTS: &str = "agents.json";
/// `state.json` in machine state: the shell's pinned apps, recents, the
/// apps it saw, what was used on each day, and the rail's layout.
const STATE: &str = "state.json";
/// The workspace folder that holds `preferences.json`.
const PREFS_FOLDER: &str = ".artidir";
const PREFERENCES: &str = "preferences.json";

fn state<'c>(call: &Call<'c>) -> Result<&'c Root> {
    call.dispatcher
        .state
        .as_deref()
        .ok_or_else(|| RpcError::unsupported("this core keeps no machine state"))
}

fn rel(name: &str) -> Result<Rel> {
    Rel::parse(name).map_err(|_| RpcError::bug(&format!("{name:?} is not a settings file's name")))
}

/// A settings file as read: its bytes, none when it is above
/// `SettingsMaxBytes`, as every reader of it takes it, so it is not valid
/// (`spec/limits.md`); and its revision, which lets the shell replace it
/// either way.
struct Loaded {
    bytes: Option<Vec<u8>>,
    revision: Revision,
}

/// A settings file as read; none when it is absent.
fn read(call: &Call<'_>, root: &Root, name: &str) -> Result<Option<Loaded>> {
    let rel = rel(name)?;
    let read = match store::read(call.ctx, root, &rel, limits::SETTINGS, &|_| true) {
        Ok(read) => Ok(Loaded {
            bytes: Some(read.bytes),
            revision: read.revision,
        }),
        Err(StoreError::TooLarge { .. }) => store::revision_of(call.ctx, root, &rel, &|_| true)
            .map(|(revision, _)| Loaded {
                bytes: None,
                revision,
            }),
        Err(error) => Err(error),
    };
    match read {
        Ok(loaded) => Ok(Some(loaded)),
        Err(StoreError::Fs(FsError::NotFound)) => Ok(None),
        Err(error) => Err(state_error(call, name, error)),
    }
}

/// Writes a settings file guarded by `base`: a replace when it names the
/// revision there, a create when none is there and none is named.
fn write(
    call: &Call<'_>,
    root: &Root,
    name: &str,
    current: Option<&Revision>,
    base: Option<&Revision>,
    bytes: &[u8],
) -> Result<Revision> {
    let rel = rel(name)?;
    let written = match (current, base) {
        (Some(_), Some(base)) => {
            store::replace(call.ctx, root, &rel, bytes, base, &|_| true, &NoHistory)
        }
        (None, None) => store::create(call.ctx, root, &rel, bytes, None, &|_| true, &NoHistory),
        (Some(current), None) => return Err(RpcError::conflict(current.as_str(), None)),
        (None, Some(_)) => {
            return Err(RpcError::conflict(Revision::of(b"").as_str(), None));
        }
    };
    match written {
        Ok(written) => Ok(written.revision),
        Err(StoreError::Conflict { current, .. }) => {
            Err(RpcError::conflict(current.as_str(), None))
        }
        Err(StoreError::Fs(FsError::Exists)) => {
            Err(RpcError::conflict(Revision::of(b"").as_str(), None))
        }
        Err(error) => Err(state_error(call, name, error)),
    }
}

/// A settings file's failure: a full volume or a refusal of the system's
/// is `unavailable`, as a file's is (`spec/api.md` §5); any other is a bug.
pub(super) fn state_error(call: &Call<'_>, name: &str, error: StoreError) -> RpcError {
    match error {
        StoreError::Fs(fs) => RpcError::without_ref(fs)
            .unwrap_or_else(|| call.internal(&format!("{name}: {error:?}"))),
        other => call.internal(&format!("{name}: {other:?}")),
    }
}

/// The value a settings file holds; none when it is not valid.
fn parsed<T: serde::de::DeserializeOwned>(bytes: Option<&[u8]>) -> Option<T> {
    serde_json::from_slice(bytes?).ok()
}

fn pretty(value: &impl serde::Serialize) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| RpcError::bug(&format!("a settings file does not serialize: {e}")))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn no_access() -> AgentAccess {
    AgentAccess {
        apps: None,
        create_apps: None,
        folders: None,
        model_writes: None,
        named: None,
        read_all: None,
        version: Some(1),
    }
}

/// `access.get`: what agents may reach and do; nothing by default.
pub(super) fn access_get(call: &Call<'_>) -> Result<Box<RawValue>> {
    let root = state(call)?;
    let (access, revision) = match read(call, root, AGENTS)? {
        Some(read) => match parsed::<AgentAccess>(read.bytes.as_deref()) {
            Some(access) => (access, Some(read.revision.to_string())),
            // Unreadable settings grant nothing; their revision lets the
            // shell replace them.
            None => (no_access(), Some(read.revision.to_string())),
        },
        None => (no_access(), None),
    };
    let missing = missing(call, &access)?;
    reply(&AccessGetResult {
        access,
        missing: (!missing.is_empty()).then_some(missing),
        revision,
    })
}

/// The Refs of `access`'s entries, of the shared set and every named set,
/// that name nothing now, in order: no folder is there for an app entry,
/// nothing for a folder entry, which may name a file, or no source of the
/// id is mounted. A window can show it; minting matches such a place as
/// written (`spec/mcp.md` §2). Each Ref costs one look at its place.
fn missing(call: &Call<'_>, access: &AgentAccess) -> Result<Vec<String>> {
    // Each Ref once, `true` where some app entry names it: it must be a
    // folder.
    let mut entries = std::collections::BTreeMap::<&String, bool>::new();
    let sets = access.named.iter().flat_map(|named| named.values());
    let apps = access.apps.iter().flatten().map(|a| &a.r#ref);
    let apps = apps.chain(
        sets.clone()
            .flat_map(|s| s.apps.iter().flatten().map(|a| &a.r#ref)),
    );
    let folders = access.folders.iter().flatten().map(|f| &f.r#ref);
    let folders = folders.chain(sets.flat_map(|s| s.folders.iter().flatten().map(|f| &f.r#ref)));
    for app in apps {
        entries.insert(app, true);
    }
    for folder in folders {
        entries.entry(folder).or_insert(false);
    }
    let mut missing = Vec::new();
    for (text, app) in entries {
        let root = Ref::parse(text).ok().and_then(|target| {
            let root = call.source(target.source())?.root.as_ref()?;
            Some((root, target))
        });
        let found = match root {
            Some((root, target)) => {
                let looked = if app {
                    root.open_dir(call.ctx, target.rel()).map(drop)
                } else {
                    root.stat(call.ctx, target.rel()).map(drop)
                };
                match looked {
                    Ok(()) => true,
                    Err(FsError::NotFound | FsError::NotAFolder) => false,
                    Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
                    // What cannot be told is not called missing.
                    Err(_) => true,
                }
            }
            None => false,
        };
        if !found {
            missing.push(text.clone());
        }
    }
    Ok(missing)
}

/// `access.set`: replaces the settings, guarded by the revision read. A
/// named set's name must be one an agent can be started as
/// (`spec/mcp.md` §2), since it names that agent's records in machine
/// state. A set new to its name begins with no proposals: those a set of
/// that name left are dropped first, and a store that cannot drop them
/// refuses the change. A set the user removes takes its proposals with
/// it, once the settings are written. The store is held throughout
/// (`spec/refs-and-storage.md` §10).
pub(super) fn access_set(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: AccessSetParams = call.params()?;
    if let Some(name) = params
        .access
        .named
        .iter()
        .flat_map(|named| named.keys())
        .find(|name| !crate::rpc::agents::is_agent_name(name))
    {
        return Err(RpcError::invalid_params(
            &format!(
                "/access/named/{}",
                name.replace('~', "~0").replace('/', "~1")
            ),
            "not a name: ^[a-z0-9][a-z0-9-]{0,63}$",
        ));
    }
    let root = state(call)?;
    let loaded = read(call, root, AGENTS)?;
    let current = loaded.as_ref().map(|r| r.revision.clone());
    let base = params
        .base_revision
        .as_deref()
        .map(|text| super::revision(text, "/baseRevision"))
        .transpose()?;
    // The names the settings hold now, as minting reads them: none from a
    // file that does not parse, or that is too large to read.
    let held: Vec<String> = loaded
        .as_ref()
        .and_then(|l| l.bytes.as_deref())
        .and_then(|bytes| serde_json::from_slice::<AgentAccess>(bytes).ok())
        .and_then(|access| access.named)
        .map(|named| named.into_keys().collect())
        .unwrap_or_default();
    let names: Vec<&str> = params
        .access
        .named
        .iter()
        .flat_map(|named| named.keys())
        .map(String::as_str)
        .collect();
    let new: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !held.iter().any(|h| h == name))
        .collect();
    let removed: Vec<&str> = held
        .iter()
        .map(String::as_str)
        .filter(|name| !names.contains(name))
        .collect();
    // A base the settings are no longer at drops nothing: the write
    // refuses it as a conflict.
    let fresh = current == base;
    let store = call
        .dispatcher
        .proposals
        .as_ref()
        .filter(|_| fresh && !(new.is_empty() && removed.is_empty()));
    let hold = match store {
        Some(store) => {
            let held = store
                .hold(call.ctx)
                .map_err(|error| call.internal(&format!("access.set: proposals: {error:?}")))?;
            store.clear(call.ctx, &held, &new).map_err(|error| {
                call.internal(&format!("access.set: proposals left by {new:?}: {error:?}"))
            })?;
            Some((store, held))
        }
        None => None,
    };
    let revision = write(
        call,
        root,
        AGENTS,
        current.as_ref(),
        base.as_ref(),
        &pretty(&params.access)?,
    )?;
    // The settings are written, so the call answers that they are; what a
    // removed set left and cannot be dropped now waits for a window and
    // for age, and no set reads it: a name taken again drops it first.
    if let Some((store, held)) = &hold
        && let Err(error) = store.clear(&call.ctx.finishing(), held, &removed)
    {
        let _ = call.internal(&format!(
            "access.set: proposals of removed sets {removed:?}: {error:?}"
        ));
    }
    reply(&AccessSetResult {
        access: params.access,
        revision: revision.to_string(),
    })
}

/// `devices.get`: the devices the user added and the listener's switch
/// and port, without any digest (decision 40); none, and off, while the
/// file is absent. A file that breaks a rule reads as none with its
/// revision, so `devices.set` can replace it.
pub(super) fn devices_get(call: &Call<'_>) -> Result<Box<RawValue>> {
    let root = state(call)?;
    let folders = call.dispatcher.device_folders(call.sources);
    let (devices, revision) = match read(call, root, DEVICES)? {
        Some(read) => (
            read.bytes
                .as_deref()
                .and_then(Managed::parse)
                .unwrap_or_else(Managed::empty)
                .shown(&folders),
            Some(read.revision.to_string()),
        ),
        None => (Managed::empty().shown(&folders), None),
    };
    reply(&DevicesGetResult { devices, revision })
}

/// `devices.add`: a device with the name the user gave it, holding
/// everything when asked and else nothing it writes, a new id, and a
/// new secret, returned this once; the file keeps only its digest. Refused
/// a name history would keep as nothing or as another device's, past
/// `DevicesMax`, and on a file that breaks a rule, which is left as it is.
pub(super) fn devices_add(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: DevicesAddParams = call.params()?;
    let name = device_name(&params.name).ok_or_else(|| {
        RpcError::invalid_params(
            "/name",
            "empty, longer than WriterNameMaxBytes, or with a character that moves or hides text",
        )
    })?;
    let root = state(call)?;
    let loaded = read(call, root, DEVICES)?;
    let current = loaded.as_ref().map(|l| l.revision.clone());
    let mut file = match &loaded {
        Some(read) => read
            .bytes
            .as_deref()
            .and_then(Managed::parse)
            .ok_or_else(|| {
                RpcError::unsupported("devices.json is not valid; it is left as it is")
            })?,
        None => Managed::empty(),
    };
    file.names_apart(&name)
        .map_err(|why| RpcError::invalid_params("/name", why))?;
    if file.len() >= limits::as_usize::DEVICES_MAX {
        return Err(RpcError::too_large(
            limits::DEVICES,
            limits::DEVICES.value + 1,
        ));
    }
    let key = call.listener_key()?;
    let (id, secret) = file
        .add(name, params.everything.unwrap_or(false))
        .ok_or_else(|| call.internal("the system gave no random bytes for a device's secret"))?;
    let revision = write(
        call,
        root,
        DEVICES,
        current.as_ref(),
        current.as_ref(),
        &pretty(&file)?,
    )?;
    reply(&DevicesAddResult {
        devices: file.shown(&call.dispatcher.device_folders(call.sources)),
        id,
        secret,
        key,
        revision: revision.to_string(),
    })
}

/// `devices.renew`: a new secret for the device the user keeps, returned
/// this once; the file keeps its digest in place of the old one, so the old
/// secret reaches no one, and the device's id, name, apps, documents, and
/// sources stay. Refused for an id the file does not hold, and on a file that
/// breaks a rule, which is left as it is.
pub(super) fn devices_renew(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: DevicesRenewParams = call.params()?;
    let root = state(call)?;
    let loaded = read(call, root, DEVICES)?;
    let current = loaded.as_ref().map(|l| l.revision.clone());
    let mut file = match &loaded {
        Some(read) => read
            .bytes
            .as_deref()
            .and_then(Managed::parse)
            .ok_or_else(|| {
                RpcError::unsupported("devices.json is not valid; it is left as it is")
            })?,
        None => Managed::empty(),
    };
    if !file.holds(&params.id) {
        return Err(RpcError::invalid_params("/id", "no device has this id"));
    }
    let key = call.listener_key()?;
    let secret = file
        .renew(&params.id)
        .ok_or_else(|| call.internal("the system gave no random bytes for a device's secret"))?;
    let revision = write(
        call,
        root,
        DEVICES,
        current.as_ref(),
        current.as_ref(),
        &pretty(&file)?,
    )?;
    reply(&DevicesRenewResult {
        devices: file.shown(&call.dispatcher.device_folders(call.sources)),
        id: params.id,
        secret,
        key,
        revision: revision.to_string(),
    })
}

/// `devices.set`: the listener on or off, its port, and the devices by id
/// — renamed, their apps, documents, and sources changed, or removed —
/// guarded by the revision read. It never adds a device or changes a
/// digest, and gives a device only a source that is mounted now, and
/// documents only in one of those it reads, that does not touch the
/// workspace, and that a walk sees whole when they are first given.
pub(super) fn devices_set(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: DevicesSetParams = call.params()?;
    let root = state(call)?;
    let loaded = read(call, root, DEVICES)?;
    let current = loaded.as_ref().map(|l| l.revision.clone());
    let base = params
        .base_revision
        .as_deref()
        .map(|text| super::revision(text, "/baseRevision"))
        .transpose()?;
    let folders = call.dispatcher.device_folders(call.sources);
    let fits = |id: &str| call.dispatcher.documents_fit(call.ctx, call.sources, id);
    let file = loaded
        .as_ref()
        .and_then(|read| read.bytes.as_deref())
        .and_then(Managed::parse)
        .unwrap_or_else(Managed::empty)
        .set(&params.devices, &folders, &fits)
        .map_err(|refused| RpcError::invalid_params(&refused.pointer, refused.why))?;
    let revision = write(
        call,
        root,
        DEVICES,
        current.as_ref(),
        base.as_ref(),
        &pretty(&file)?,
    )?;
    reply(&DevicesSetResult {
        devices: file.shown(&folders),
        revision: revision.to_string(),
    })
}

fn no_state() -> ShellState {
    ShellState {
        days: None,
        layout: None,
        pins: None,
        recents: None,
        seen: None,
        version: Some(1),
    }
}

/// The entries that are Refs by their grammar; a source need not be
/// configured, so a pin outlives an unmounted volume.
fn refs_only(list: Option<Vec<String>>) -> Option<Vec<String>> {
    list.map(|list| list.into_iter().filter(|r| Ref::parse(r).is_ok()).collect())
}

/// The entries whose Ref is one by its grammar and whose time is RFC 3339.
fn seen_only(list: Option<Vec<ShellStateSeenItem>>) -> Option<Vec<ShellStateSeenItem>> {
    list.map(|list| {
        list.into_iter()
            .filter(|s| Ref::parse(&s.r#ref).is_ok() && parse_rfc3339(&s.at).is_some())
            .collect()
    })
}

/// The days of use that are calendar days, each older than the one kept
/// before it, with what was used on each that is a Ref by its grammar,
/// once; a day left with nothing is left out.
fn days_only(list: Option<Vec<ShellStateDay>>) -> Option<Vec<ShellStateDay>> {
    list.map(|list| {
        let mut before = i64::MAX;
        list.into_iter()
            .filter_map(|item| {
                let day = parse_day(&item.day).filter(|day| *day < before)?;
                let mut once = HashSet::new();
                let used: Vec<String> = item
                    .used
                    .into_iter()
                    .filter(|r| Ref::parse(r).is_ok() && once.insert(r.clone()))
                    .collect();
                if used.is_empty() {
                    return None;
                }
                before = day;
                Some(ShellStateDay {
                    day: item.day,
                    used,
                })
            })
            .collect()
    })
}

/// Refuses days of use that are not calendar days, newest first and each
/// once, each with Refs, each once, within `DaysMax` and `DayUsedMax`.
fn check_days(days: &[ShellStateDay]) -> Result<()> {
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    if count(days.len()) > limits::DAYS.value {
        return Err(RpcError::too_large(limits::DAYS, count(days.len())));
    }
    let mut before = i64::MAX;
    for (i, item) in days.iter().enumerate() {
        let Some(day) = parse_day(&item.day) else {
            return Err(RpcError::invalid_params(
                &format!("/state/days/{i}/day"),
                "not a calendar day, as 2026-11-12 is",
            ));
        };
        if day >= before {
            return Err(RpcError::invalid_params(
                &format!("/state/days/{i}/day"),
                "not older than the day before it",
            ));
        }
        before = day;
        if count(item.used.len()) > limits::DAY_USED.value {
            return Err(RpcError::too_large(
                limits::DAY_USED,
                count(item.used.len()),
            ));
        }
        let mut once = HashSet::new();
        for (j, used) in item.used.iter().enumerate() {
            if Ref::parse(used).is_err() {
                return Err(RpcError::invalid_ref());
            }
            if !once.insert(used.as_str()) {
                return Err(RpcError::invalid_params(
                    &format!("/state/days/{i}/used/{j}"),
                    "a Ref the day already holds",
                ));
            }
        }
    }
    Ok(())
}

/// What the user used on each day, newest first, as `state.json` in
/// `state` keeps it and `state.get` gives it; nothing when the file is
/// absent or not valid. For `artidir usage` (`core/report`).
pub(crate) fn days_of_use(ctx: &Ctx, state: &Root) -> Vec<ShellStateDay> {
    match prefs::load::<ShellState>(ctx, state, STATE) {
        Ok(Some((shell, _))) if shell.version.is_none_or(|v| v == 1) => {
            days_only(shell.days).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// A group's name the layout keeps: some text that is not only spaces,
/// within `GroupNameMaxBytes`.
fn group_name_fits(name: &str) -> bool {
    !name.trim().is_empty()
        && u64::try_from(name.len()).is_ok_and(|n| n <= limits::GROUP_NAME.value)
}

/// The layout's entries that place an app by a Ref where no entry before
/// placed it, and its groups named where none before was, each with the
/// apps it places; a group left with none is left out too.
fn layout_only(list: Option<Vec<ShellStateLayoutItem>>) -> Option<Vec<ShellStateLayoutItem>> {
    list.map(|list| {
        let mut placed = HashSet::new();
        let mut named = HashSet::new();
        list.into_iter()
            .filter_map(|item| match item {
                ShellStateLayoutItem {
                    r#ref: Some(app),
                    group: None,
                    apps: None,
                } => (Ref::parse(&app).is_ok() && placed.insert(app.clone())).then_some(
                    ShellStateLayoutItem {
                        r#ref: Some(app),
                        group: None,
                        apps: None,
                    },
                ),
                ShellStateLayoutItem {
                    r#ref: None,
                    group: Some(name),
                    apps: Some(apps),
                } => {
                    if !group_name_fits(&name) || named.contains(&name) {
                        return None;
                    }
                    let apps: Vec<String> = apps
                        .into_iter()
                        .filter(|app| Ref::parse(app).is_ok() && placed.insert(app.clone()))
                        .collect();
                    if apps.is_empty() {
                        return None;
                    }
                    named.insert(name.clone());
                    Some(ShellStateLayoutItem {
                        r#ref: None,
                        group: Some(name),
                        apps: Some(apps),
                    })
                }
                _ => None,
            })
            .collect()
    })
}

/// Refuses a layout that is not apps (`{ref}`) and groups (`{group, apps}`)
/// placing each app once by its Ref, with each group named once by some
/// text and holding an app, within `LayoutGroupsMax`, `LayoutAppsMax`, and
/// `GroupNameMaxBytes`.
fn check_layout(layout: &[ShellStateLayoutItem]) -> Result<()> {
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let groups = count(layout.iter().filter(|item| item.group.is_some()).count());
    if groups > limits::LAYOUT_GROUPS.value {
        return Err(RpcError::too_large(limits::LAYOUT_GROUPS, groups));
    }
    let apps = layout
        .iter()
        .map(|item| {
            count(
                item.apps
                    .as_ref()
                    .map_or(usize::from(item.r#ref.is_some()), Vec::len),
            )
        })
        .fold(0u64, u64::saturating_add);
    if apps > limits::LAYOUT_APPS.value {
        return Err(RpcError::too_large(limits::LAYOUT_APPS, apps));
    }
    let mut placed = HashSet::new();
    let mut named = HashSet::new();
    let mut place = |app: &str, pointer: String| -> Result<()> {
        if Ref::parse(app).is_err() {
            return Err(RpcError::invalid_ref());
        }
        if !placed.insert(app.to_owned()) {
            return Err(RpcError::invalid_params(
                &pointer,
                "an app the layout already placed",
            ));
        }
        Ok(())
    };
    for (i, item) in layout.iter().enumerate() {
        match (&item.r#ref, &item.group, &item.apps) {
            (Some(app), None, None) => place(app, format!("/state/layout/{i}/ref"))?,
            (None, Some(name), Some(members)) => {
                if name.trim().is_empty() {
                    return Err(RpcError::invalid_params(
                        &format!("/state/layout/{i}/group"),
                        "a group needs a name",
                    ));
                }
                let bytes = count(name.len());
                if bytes > limits::GROUP_NAME.value {
                    return Err(RpcError::too_large(limits::GROUP_NAME, bytes));
                }
                if !named.insert(name.as_str()) {
                    return Err(RpcError::invalid_params(
                        &format!("/state/layout/{i}/group"),
                        "a name another group has",
                    ));
                }
                if members.is_empty() {
                    return Err(RpcError::invalid_params(
                        &format!("/state/layout/{i}/apps"),
                        "a group holds at least one app",
                    ));
                }
                for (j, app) in members.iter().enumerate() {
                    place(app, format!("/state/layout/{i}/apps/{j}"))?;
                }
            }
            _ => {
                return Err(RpcError::invalid_params(
                    &format!("/state/layout/{i}"),
                    "neither an app ({ref}) nor a group ({group, apps})",
                ));
            }
        }
    }
    Ok(())
}

/// `state.get`: the pinned apps, the recents, when each app was seen, what
/// was used on each day, and the rail's layout; none by default. A file that
/// does not parse reads as empty, with its revision so the shell can
/// replace it.
pub(super) fn state_get(call: &Call<'_>) -> Result<Box<RawValue>> {
    let root = state(call)?;
    let (state, revision) = match read(call, root, STATE)? {
        Some(read) => {
            let state = match parsed::<ShellState>(read.bytes.as_deref()) {
                Some(state) if state.version.is_none_or(|v| v == 1) => ShellState {
                    days: days_only(state.days),
                    layout: layout_only(state.layout),
                    pins: refs_only(state.pins),
                    recents: refs_only(state.recents),
                    seen: seen_only(state.seen),
                    version: Some(1),
                },
                _ => no_state(),
            };
            (state, Some(read.revision.to_string()))
        }
        None => (no_state(), None),
    };
    reply(&StateGetResult { state, revision })
}

/// `state.set`: replaces the state, guarded by the revision read; each list
/// holds Refs, at most `PinsMax` pins and `RecentsMax` recents, at most
/// `SeenMax` apps seen, each at an RFC 3339 time, the days of use
/// `check_days` keeps, and a layout `check_layout` keeps.
pub(super) fn state_set(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: StateSetParams = call.params()?;
    let root = state(call)?;
    for (list, cap) in [
        (&params.state.pins, limits::PINS),
        (&params.state.recents, limits::RECENTS),
    ] {
        let list = list.as_deref().unwrap_or_default();
        let count = u64::try_from(list.len()).unwrap_or(u64::MAX);
        if count > cap.value {
            return Err(RpcError::too_large(cap, count));
        }
        if list.iter().any(|r| Ref::parse(r).is_err()) {
            return Err(RpcError::invalid_ref());
        }
    }
    let seen = params.state.seen.as_deref().unwrap_or_default();
    let count = u64::try_from(seen.len()).unwrap_or(u64::MAX);
    if count > limits::SEEN.value {
        return Err(RpcError::too_large(limits::SEEN, count));
    }
    for (i, item) in seen.iter().enumerate() {
        if Ref::parse(&item.r#ref).is_err() {
            return Err(RpcError::invalid_ref());
        }
        if parse_rfc3339(&item.at).is_none() {
            return Err(RpcError::invalid_params(
                &format!("/state/seen/{i}/at"),
                "not an RFC 3339 time",
            ));
        }
    }
    check_days(params.state.days.as_deref().unwrap_or_default())?;
    check_layout(params.state.layout.as_deref().unwrap_or_default())?;
    let current = read(call, root, STATE)?.map(|r| r.revision);
    let base = params
        .base_revision
        .as_deref()
        .map(|text| super::revision(text, "/baseRevision"))
        .transpose()?;
    let state = ShellState {
        version: Some(1),
        ..params.state
    };
    let revision = write(
        call,
        root,
        STATE,
        current.as_ref(),
        base.as_ref(),
        &pretty(&state)?,
    )?;
    reply(&StateSetResult {
        state,
        revision: revision.to_string(),
    })
}

/// Where `preferences.json` is: the workspace's `.artidir/` folder, or
/// machine state's folder while no workspace folder is configured
/// (`spec/refs-and-storage.md` §6).
enum PrefsRoot<'c> {
    Workspace(Root),
    Machine(&'c Root),
}

impl std::ops::Deref for PrefsRoot<'_> {
    type Target = Root;

    fn deref(&self) -> &Root {
        match self {
            PrefsRoot::Workspace(root) => root,
            PrefsRoot::Machine(root) => root,
        }
    }
}

/// The folder that holds `preferences.json`: the workspace's `.artidir/`,
/// none when it is absent and not to be made; with no workspace folder
/// configured, machine state's. A workspace folder that is configured but
/// unavailable is `unavailable`: machine state never stands in for it.
fn prefs_root<'c>(call: &Call<'c>, create: bool) -> Result<Option<PrefsRoot<'c>>> {
    let Some(source) = call.source(&SourceId::main()) else {
        return state(call).map(|root| Some(PrefsRoot::Machine(root)));
    };
    let main = source
        .root
        .clone()
        .ok_or_else(|| RpcError::unavailable_source(&SourceId::main()))?;
    let id = SourceId::own(OwnRoot::Prefs);
    match main.open_hidden(call.ctx, PREFS_FOLDER, id, create) {
        Ok(root) => Ok(Some(PrefsRoot::Workspace(root))),
        Err(FsError::NotFound) if !create => Ok(None),
        Err(error) => Err(RpcError::without_ref(error)
            .unwrap_or_else(|| call.internal(&format!("{PREFS_FOLDER}: {error:?}")))),
    }
}

fn default_preferences() -> JsonObject {
    let mut preferences = Map::new();
    preferences.insert("version".to_owned(), Value::from(1));
    preferences
}

/// The preferences, their revision, and an advisory when the file is
/// ignored: defaults stand in for one that is too large or not an object.
fn load_preferences(
    call: &Call<'_>,
    root: Option<&Root>,
) -> Result<(JsonObject, Option<Revision>, Option<&'static str>)> {
    let Some(read) = root
        .map(|root| read(call, root, PREFERENCES))
        .transpose()?
        .flatten()
    else {
        return Ok((default_preferences(), None, None));
    };
    let Some(bytes) = read.bytes.filter(|bytes| {
        u64::try_from(bytes.len()).is_ok_and(|n| n <= limits::PREFERENCES_MAX_BYTES)
    }) else {
        return Ok((
            default_preferences(),
            Some(read.revision),
            Some("preferences_too_large"),
        ));
    };
    match serde_json::from_slice::<JsonObject>(&bytes) {
        Ok(preferences) => Ok((preferences, Some(read.revision), None)),
        Err(_) => Ok((
            default_preferences(),
            Some(read.revision),
            Some("preferences_invalid"),
        )),
    }
}

/// `prefs.get`.
pub(super) fn prefs_get(call: &Call<'_>) -> Result<Box<RawValue>> {
    let root = prefs_root(call, false)?;
    let (preferences, revision, advisory) = load_preferences(call, root.as_deref())?;
    reply(&PrefsGetResult {
        advisory: advisory.map(str::to_owned),
        preferences,
        revision: revision.map(|r| r.to_string()),
    })
}

/// RFC 7386 JSON Merge Patch.
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    if let Value::Object(target) = target {
        for (key, value) in patch {
            if value.is_null() {
                target.remove(key);
            } else {
                merge(target.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
    }
}

/// `prefs.set`: a merge patch on the preferences, guarded by the revision
/// read. A file that was ignored is replaced only when its revision is
/// named: the explicit reset.
pub(super) fn prefs_set(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: PrefsSetParams = call.params()?;
    let root =
        prefs_root(call, true)?.ok_or_else(|| call.internal("the .artidir folder was not made"))?;
    let (preferences, current, _) = load_preferences(call, Some(&root))?;
    let base = params
        .base_revision
        .as_deref()
        .map(|text| super::revision(text, "/baseRevision"))
        .transpose()?;
    let mut value = Value::Object(preferences);
    merge(&mut value, &Value::Object(params.patch));
    let Value::Object(preferences) = value else {
        return Err(call.internal("a merged object"));
    };
    let bytes = pretty(&preferences)?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > limits::PREFERENCES.value {
        return Err(RpcError::too_large(limits::PREFERENCES, size));
    }
    let revision = write(
        call,
        &root,
        PREFERENCES,
        current.as_ref(),
        base.as_ref(),
        &bytes,
    )?;
    reply(&PrefsSetResult {
        preferences,
        revision: revision.to_string(),
    })
}

/// A native path from the folder picker: it must be absolute.
fn picked(path: &str) -> Result<&Path> {
    let path = Path::new(path);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(RpcError::invalid_params("/path", "an absolute path"))
    }
}

fn sources_error(call: &Call<'_>, id: &SourceId, error: SourcesError) -> RpcError {
    match error {
        SourcesError::NotMachine => {
            RpcError::unsupported("the sources were given, not read from machine state")
        }
        SourcesError::Unavailable => RpcError::unavailable_source(id),
        SourcesError::Workspace => RpcError::refused(Why::Workspace, None, Some(Op::Mount)),
        SourcesError::Unknown => RpcError::not_found(&Ref::new(id.clone(), Rel::root())),
        SourcesError::Overlap(Overlap::In { source, at }) => RpcError::overlap(
            at.map(|at| Ref::new(source.clone(), at)).as_ref(),
            std::slice::from_ref(&source),
        ),
        SourcesError::Overlap(Overlap::Around(sources)) => RpcError::overlap(None, &sources),
        SourcesError::Overlap(Overlap::MachineState) => RpcError::machine_state(),
        SourcesError::Overlap(Overlap::Unknown {
            sources,
            machine_state,
        }) => RpcError::overlap_unknown(&sources, machine_state),
        SourcesError::Settings(error) => settings_error(call, error),
    }
}

/// The source `id` as `source.list` describes it.
fn source_info(call: &Call<'_>, id: &SourceId) -> Result<SourceInfo> {
    let sources = call.dispatcher.snapshot();
    let source = sources
        .iter()
        .find(|s| &s.id == id)
        .ok_or_else(|| call.internal("a source just recorded is not listed"))?;
    Ok(source.info())
}

/// `source.setMain`: the workspace folder the user chose — the one the
/// picker returned, or without a path the default folder, made if absent.
/// When the folder is another, records keyed by `main:` Refs — agent
/// grants, network consents, pins, recents, and what each device may
/// write — are cleared, since they
/// would follow their paths into other files, and guests in the old
/// workspace end (`spec/refs-and-storage.md` §1). A record that cannot be
/// cleared, in a file that does not parse, refuses the change before
/// anything changes; a device's writes are taken away before the folder
/// changes, so no device is ever minted from a record that names the new
/// folder's files. A folder that is, is inside, or is around a mounted
/// source's is refused before any of it. Then the folder is seeded (§7).
pub(super) fn source_set_main(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: SourceSetMainParams = call.params()?;
    let main = SourceId::main();
    if !call.dispatcher.sources_from_machine() {
        return Err(sources_error(call, &main, SourcesError::NotMachine));
    }
    let default;
    let path = match &params.path {
        Some(path) => {
            let path = picked(path)?;
            call.dispatcher
                .may_be_main(call.ctx, path)
                .map_err(|error| sources_error(call, &main, error))?;
            path
        }
        None => {
            default = call
                .dispatcher
                .default_workspace(call.ctx)
                .map_err(|error| sources_error(call, &main, error))?;
            default.as_path()
        }
    };
    let before = call
        .sources
        .iter()
        .find(|s| s.id.is_main())
        .map(|s| s.path.clone());
    let another = before.as_deref() != Some(path);
    if another {
        let state = state(call)?;
        clearable(call.ctx, state).map_err(|e| settings_error(call, e))?;
        forget_writes(call.ctx, state).map_err(|e| settings_error(call, e))?;
    }
    call.dispatcher
        .set_main(call.ctx, path)
        .map_err(|error| sources_error(call, &main, error))?;
    if another {
        clear_source(call.ctx, state(call)?, &main).map_err(|e| settings_error(call, e))?;
    }
    // Seeded whether or not it was in use: what was seeded there already
    // is recorded, and is never written again (`spec/refs-and-storage.md` §7).
    call.dispatcher.seed_workspace(call.ctx);
    reply(&SourceSetMainResult {
        source: source_info(call, &main)?,
    })
}

/// `source.mount`: the folder the user picked becomes a source named after
/// it (`spec/refs-and-storage.md` §1), unless it is inside or around
/// another source's, which is refused before anything is written; a
/// source's own folder, by whatever path, answers that source. An id it
/// just took is no device's:
/// a record that still names it — left by a version of artidir that did
/// not clear it, or by a hand — is cleared, and when it cannot be, the
/// folder is not mounted.
pub(super) fn source_mount(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: SourceMountParams = call.params()?;
    let path = picked(&params.path)?;
    let id = call.dispatcher.mount(call.ctx, path).map_err(|error| {
        let name = path
            .file_name()
            .map(|n| source_id_from(&n.to_string_lossy()))
            .and_then(|id| SourceId::parse(&id).ok())
            .unwrap_or_else(SourceId::main);
        sources_error(call, &name, error)
    })?;
    // Mounted, the request is not stopped before it answers
    // (`spec/refs-and-storage.md` §5).
    let ctx = &call.ctx.finishing();
    let taken = !id.is_main() && !call.sources.iter().any(|s| s.id == id);
    if taken && let Err(error) = forget_source(ctx, state(call)?, &id) {
        // Taken back, so no device reads it; the user adds it again.
        let _ = call.dispatcher.unmount(ctx, &id);
        return Err(settings_error(call, error));
    }
    reply(&SourceMountResult {
        source: source_info(call, &id)?,
    })
}

/// `source.unmount`: the folder stops being a source; its guests end, as
/// does what guests elsewhere held in it, and the records keyed by its
/// Refs are cleared, so a folder mounted later under the same id inherits
/// none of them. It is taken from every device that was given it first,
/// before it goes, and when that cannot be written nothing changes
/// (decision 40).
pub(super) fn source_unmount(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: SourceUnmountParams = call.params()?;
    let id = SourceId::parse(&params.id).map_err(|_| RpcError::invalid_ref())?;
    if call.dispatcher.sources_from_machine() && !id.is_main() {
        forget_source(call.ctx, state(call)?, &id).map_err(|e| settings_error(call, e))?;
    }
    call.dispatcher
        .unmount(call.ctx, &id)
        .map_err(|error| sources_error(call, &id, error))?;
    clear_source(call.ctx, state(call)?, &id).map_err(|e| settings_error(call, e))?;
    reply(&SourceUnmountResult {})
}

/// Whether `clear_source` can clear what it clears: `agents.json` and
/// `consents.json` each absent or parsed. `state.json` is left as it is
/// when it does not parse, and holds no authority.
fn clearable(ctx: &Ctx, state: &Root) -> std::result::Result<(), SettingsError> {
    prefs::load::<AgentAccess>(ctx, state, AGENTS)?;
    prefs::load::<Consents>(ctx, state, CONSENTS)?;
    Ok(())
}

/// Removes the records keyed by `source`'s Refs from `agents.json`,
/// `consents.json`, and `state.json`, leaving files that are absent absent
/// and a `state.json` that does not parse as it is. A bound folder is
/// keyed by two Refs, its app's and its own, and goes with either. A
/// record that holds only lists is kept as one that holds anything else.
fn clear_source(
    ctx: &Ctx,
    state: &Root,
    source: &SourceId,
) -> std::result::Result<(), SettingsError> {
    let prefix = format!("{source}:");
    let named = |text: &str| text.starts_with(&prefix);
    if prefs::load::<AgentAccess>(ctx, state, AGENTS)?.is_some() {
        prefs::update(ctx, state, AGENTS, |access: &mut AgentAccess| {
            if let Some(apps) = &mut access.apps {
                apps.retain(|a| !named(&a.r#ref));
            }
            if let Some(folders) = &mut access.folders {
                folders.retain(|f| !named(&f.r#ref));
            }
            // Each agent's set loses the source's Refs too, so a folder
            // mounted later under that id is no agent's until the user
            // gives it.
            for set in access.named.iter_mut().flat_map(|named| named.values_mut()) {
                if let Some(apps) = &mut set.apps {
                    apps.retain(|a| !named(&a.r#ref));
                }
                if let Some(folders) = &mut set.folders {
                    folders.retain(|f| !named(&f.r#ref));
                }
            }
        })?;
    }
    if prefs::load::<Consents>(ctx, state, CONSENTS)?.is_some() {
        prefs::update(ctx, state, CONSENTS, |consents: &mut Consents| {
            consents.consents.retain(|c| !named(&c.app));
            for record in &mut consents.consents {
                record.folders.retain(|b| !named(&b.folder));
            }
            consents.consents.retain(|c| !c.is_empty());
        })?;
    }
    match prefs::load::<ShellState>(ctx, state, STATE) {
        Ok(Some(_)) => {
            prefs::update(ctx, state, STATE, |shell: &mut ShellState| {
                for list in [&mut shell.pins, &mut shell.recents].into_iter().flatten() {
                    list.retain(|r| !named(r));
                }
                if let Some(seen) = &mut shell.seen {
                    seen.retain(|s| !named(&s.r#ref));
                }
                // A day left with nothing used goes too.
                if let Some(days) = &mut shell.days {
                    days.retain_mut(|day| {
                        day.used.retain(|r| !named(r));
                        !day.used.is_empty()
                    });
                }
                // A group left with none of its apps goes too.
                if let Some(layout) = &mut shell.layout {
                    layout.retain_mut(|item| match (&item.r#ref, &mut item.apps) {
                        (Some(app), _) => !named(app),
                        (None, Some(apps)) => {
                            apps.retain(|app| !named(app));
                            !apps.is_empty()
                        }
                        (None, None) => true,
                    });
                }
            })?;
        }
        Ok(None) | Err(SettingsError::Invalid) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// What a settings file in machine state that could not be changed
/// answers: a full disk or a refusal is `unavailable` with why
/// (`spec/api.md` §5), and only what nothing explains is `internal`.
pub(super) fn settings_error(call: &Call<'_>, error: SettingsError) -> RpcError {
    match error {
        SettingsError::Invalid => RpcError::unsupported(
            "a settings file in machine state is not valid; it is left as it is",
        ),
        SettingsError::Busy => RpcError::unsupported("other writers kept changing a settings file"),
        SettingsError::Store(error) => state_error(call, "settings", error),
    }
}

impl Default for ShellState {
    fn default() -> ShellState {
        no_state()
    }
}

impl Default for AgentAccess {
    fn default() -> AgentAccess {
        no_access()
    }
}
