//! `devices.json` (`spec/refs-and-storage.md` §6) and the `device`
//! principal (`spec/capabilities.md` §3, decision 40): the devices the user
//! added on the Mac, whether the device listener is on, and its port. The
//! listener reads the file at each hello and before each request, and
//! mints a device's capability from its record: the workspace to read, the
//! apps and documents the user let it write, and the mounted folders the
//! user let it read (decision 40). The file keeps only the
//! digest of each device's secret, so a reader of machine state cannot
//! speak as a device; a file that does not parse, or breaks any of its
//! rules, authenticates no one.

use super::api::{CoreHelloResultDevice, Devices, DevicesDevice, DevicesReach};
use super::dispatch::{Dispatcher, SOURCES, Source};
use super::principals::{apps_in, device_app_grants, documents_grant};
use crate::ctx::Ctx;
use crate::fsroot::FsError;
use crate::fsroot::Root;
use crate::fsroot::secret::random_bytes;
use crate::limits;
use crate::manifest::DATABASE_LOG;
use crate::policy::{Bound, Capability, Grant, Op, OpSet, Principal, PrincipalKind};
use crate::prefs::{self, CONSENTS, Consents, SettingsError};
use crate::refs::{Ref, Rel, SourceId};
use crate::store::{self, StoreError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::PoisonError;
use std::time::SystemTime;

/// `devices.json` in machine state.
pub(crate) const DEVICES: &str = "devices.json";

/// A device's secret: 32 bytes written as 64 lowercase hex digits.
const SECRET_DIGITS: usize = 64;

/// One device's record in `devices.json`, without its secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRecord {
    /// `d-` and 16 lowercase hex digits, made by the core.
    pub id: String,
    /// The name the user gave it on the Mac.
    pub name: String,
    /// Whether it holds every switch below, for what is here now and what
    /// comes later (decision 40).
    pub everything: bool,
    /// The `main:` Refs of the apps whose `data/` it may write.
    pub apps: Vec<String>,
    /// Whether it may write documents in `main`.
    pub documents: bool,
    /// The ids of the mounted sources it may read, list, and watch.
    pub sources: Vec<String>,
    /// The ids of the mounted sources it may write documents in: of those
    /// it reads.
    pub document_sources: Vec<String>,
    /// The SHA-256 of its secret's text.
    digest: [u8; 32],
    /// For a device given everything: `sources.json` as it was when this
    /// was read. What such a device holds changes with the sources, so its
    /// record does, and its connection ends as when a folder is given or
    /// taken back by name.
    sources_read: Option<Stamp>,
}

/// `devices.json` as read: nothing on and no device while the file is
/// absent, above `SettingsMaxBytes`, or not valid.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceSettings {
    /// Whether the listener serves.
    pub on: bool,
    /// The listener's TCP port, as the desktop app passes it.
    pub port: Option<u16>,
    pub devices: Vec<DeviceRecord>,
    /// The file as it was when read; none while absent.
    stamp: Option<Stamp>,
}

impl DeviceSettings {
    /// The device whose secret `secret` is, while the listener is on. The
    /// digest is compared with every device's in constant time, and every
    /// device is compared, so how long it takes says nothing of which, if
    /// any, matched.
    pub fn authenticate(&self, secret: &str) -> Option<&DeviceRecord> {
        if !self.on || !is_secret(secret) {
            return None;
        }
        let digest: [u8; 32] = Sha256::digest(secret.as_bytes()).into();
        let mut found = None;
        for device in &self.devices {
            if same(&device.digest, &digest) {
                found = Some(device);
            }
        }
        found
    }

    /// The record of the device `id`, if the file still holds it.
    pub fn record(&self, id: &str) -> Option<&DeviceRecord> {
        self.devices.iter().find(|d| d.id == id)
    }
}

/// Whether two digests are equal, looking at every byte whatever differs.
fn same(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut differ = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        differ |= x ^ y;
    }
    differ == 0
}

/// Whether `text`, as a record holds it, is the id of `source`.
fn names(text: &str, source: &SourceId) -> bool {
    SourceId::parse(text).is_ok_and(|id| id == *source)
}

fn is_secret(text: &str) -> bool {
    text.len() == SECRET_DIGITS && text.bytes().all(is_lower_hex)
}

fn is_lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

/// The digest `devices.json` keeps of `secret`: `sha256:` and the lowercase
/// hex SHA-256 of its text.
pub fn secret_digest(secret: &str) -> String {
    store::Revision::of(secret.as_bytes()).to_string()
}

/// What a device holds while its connection lasts, as `core.hello` tells
/// it: its name, and what it was given to write when it was minted — the
/// apps whose `data/` it may write, whether it holds documents in `main`,
/// and the mounted sources it holds documents in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldDevice {
    pub(crate) name: String,
    /// Whether its record gives it everything, an app made since among it.
    pub(crate) everything: bool,
    pub(crate) apps: Vec<Ref>,
    pub(crate) documents: bool,
    pub(crate) document_sources: Vec<SourceId>,
}

impl Dispatcher {
    /// `devices.json` as it is now. Nothing without machine state.
    pub fn device_settings(&self, ctx: &Ctx) -> DeviceSettings {
        let Some(state) = &self.state else {
            return DeviceSettings::default();
        };
        let stamp = stamp_of(ctx, state, DEVICES);
        let sources = stamp_of(ctx, state, SOURCES);
        let mut settings = DeviceSettings {
            stamp,
            ..read(ctx, state)
        };
        for device in settings.devices.iter_mut().filter(|d| d.everything) {
            device.sources_read = sources;
        }
        settings
    }

    /// `devices.json` again, when it may have changed since `since` was
    /// read: its stamp differs, or, where a device is given everything,
    /// that of `sources.json`. None while they are as they were.
    pub fn device_settings_since(
        &self,
        ctx: &Ctx,
        since: &DeviceSettings,
    ) -> Option<DeviceSettings> {
        let state = self.state.as_ref()?;
        let everything = since.devices.iter().find(|d| d.everything);
        if stamp_of(ctx, state, DEVICES) == since.stamp
            && everything.is_none_or(|d| stamp_of(ctx, state, SOURCES) == d.sources_read)
        {
            return None;
        }
        Some(self.device_settings(ctx))
    }

    /// Mints the capability of the device `record` names, and returns the
    /// principal to call as (decision 40): read, list, and watch the whole
    /// workspace, `main`; write, create, and delete in the `data/` of each
    /// app the record names, under the app's rules; and, with `documents`,
    /// write and create Markdown and text files outside every app folder
    /// found now. Of the mounted sources the record names, read, list, and
    /// watch on each that is a source now, whose root is open, and that
    /// does not touch machine state (`touches_state`); and, of those, the
    /// documents grant in each the record names for documents, when a
    /// walk sees that folder whole. Never another
    /// write there. Nothing on any other source. The source table is read again
    /// first, as each request reads it, so the grants are made in the
    /// folders the sources are now. A record of everything names each of
    /// these: every app found in `main` now, documents in `main`, and every
    /// such source, to read and for documents.
    pub fn mint_device(&self, ctx: &Ctx, record: &DeviceRecord) -> Principal {
        self.refresh(ctx);
        let principal = Principal::device(&record.id);
        let reads = OpSet::of(&[Op::Read, Op::List, Op::Watch]);
        let mut grants = vec![Grant::new(SourceId::main(), Rel::root(), reads)];
        // The mounted sources it holds documents in, which `core.hello`
        // tells: only where it reads, and where the grant was minted.
        let mut document_sources = Vec::new();
        for source in self.snapshot().iter() {
            let named =
                |ids: &[String]| record.everything || ids.iter().any(|id| names(id, &source.id));
            if source.id.is_main() || !named(&record.sources) {
                continue;
            }
            let Some(root) = source.root.as_ref().filter(|r| !self.touches_state(r)) else {
                continue;
            };
            grants.push(Grant::new(source.id.clone(), Rel::root(), reads));
            if named(&record.document_sources)
                && !self.touches_main(root)
                && let Some(grant) = documents_grant(ctx, &source.id, root)
            {
                grants.push(grant);
                document_sources.push(source.id.clone());
            }
        }
        let main = self
            .snapshot()
            .iter()
            .find(|s| s.id == SourceId::main())
            .and_then(|s| s.root.clone());
        let apps: Vec<Ref> = match &main {
            Some(root) if record.everything => apps_in(ctx, root),
            _ => record
                .apps
                .iter()
                .filter_map(|text| Ref::parse_known(text, |id| *id == SourceId::main()).ok())
                .collect(),
        };
        // What it was given, which `core.hello` tells: an app whose data
        // it may write, and documents when that grant was minted.
        let mut given = Vec::new();
        let mut documents = false;
        if let Some(root) = &main {
            for app in apps {
                let app_grants = device_app_grants(ctx, root, &app);
                if app_grants.iter().any(|g| g.ops.contains(Op::Write)) {
                    given.push(app);
                }
                grants.extend(app_grants);
            }
            if (record.everything || record.documents)
                && let Some(grant) = documents_grant(ctx, &SourceId::main(), root)
            {
                grants.push(grant);
                documents = true;
            }
        }
        self.mint(Capability {
            principal: principal.clone(),
            grants,
            hosts: Vec::new(),
            agent: None,
        });
        self.devices
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                record.id.clone(),
                HeldDevice {
                    name: record.name.clone(),
                    everything: record.everything,
                    apps: given,
                    documents,
                    document_sources,
                },
            );
        principal
    }

    /// Gives the device `principal`, when its record gives it everything,
    /// what minting gives in the app at `app` of `root`, `main`'s folder:
    /// one made since it connected joins as the device looks at it, before
    /// it connects again. Whether the device writes the app's data now.
    pub(crate) fn join_device(
        &self,
        ctx: &Ctx,
        principal: &Principal,
        root: &Root,
        app: &Ref,
    ) -> bool {
        let everything = principal.kind == PrincipalKind::Device
            && app.source().is_main()
            && self
                .devices
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&principal.id)
                .is_some_and(|held| held.everything);
        if !everything {
            return false;
        }
        let joins = device_app_grants(ctx, root, app);
        let writes = joins.iter().any(|g| g.ops.contains(Op::Write));
        if writes {
            self.change_minted(principal, |grants| grants.extend(joins));
            let mut devices = self.devices.write().unwrap_or_else(PoisonError::into_inner);
            if let Some(held) = devices.get_mut(&principal.id) {
                held.apps.push(app.clone());
            }
        }
        writes
    }

    /// Ends, for each open guest of the device `id`, every folder and
    /// database the user bound to its app that is no longer the one bound
    /// now (`spec/capabilities.md` §5): the Mac's window takes one back
    /// in a process of its own, and `consents.json` is all that tells the
    /// one a device is served by. A host that serves devices asks it at
    /// each look at the device's record, so before each request.
    ///
    /// The file is read again for the guests that were not judged against
    /// it as it is: one that opened since is judged at the next look,
    /// whatever the file it was minted from said. The stamp a guest keeps
    /// is the one before the file was read, so a file changed meanwhile is
    /// read again. A file that cannot be read binds nothing.
    pub fn end_unbound_folders(&self, ctx: &Ctx, id: &str) {
        let Some(state) = &self.state else {
            return;
        };
        let device = Principal::device(id);
        let stamp = stamp_of(ctx, state, CONSENTS);
        let unjudged = self.guests_unjudged(&device, stamp);
        if unjudged.is_empty() {
            return;
        }
        let consents = match prefs::load::<Consents>(ctx, state, CONSENTS) {
            Err(SettingsError::Store(StoreError::Fs(FsError::Stopped(_)))) => return,
            loaded => loaded.ok().flatten().map(|(consents, _)| consents),
        };
        let named = |name: Option<&str>| name.and_then(|text| Ref::parse(text).ok());
        self.judge_folders(&unjudged, stamp, |app, bound, identity, at| {
            let consents = consents.as_ref();
            let of = app.to_string();
            match bound {
                Bound::Folder(name) => {
                    let bound = consents.and_then(|c| c.bound(&of, name, identity));
                    named(bound.map(|b| b.folder.as_str())).as_ref() == Some(at)
                }
                Bound::OwnDatabase(_) => true,
                Bound::Database(name) => {
                    named(consents.and_then(|c| c.database(&of, name, identity))).is_some_and(
                        |file| file == *at || format!("{file}{DATABASE_LOG}") == at.to_string(),
                    )
                }
            }
        });
    }

    /// The name the user gave the device that `principal` is, or that
    /// opened the guest `principal` is, while it is connected: the `by` of
    /// its writes in history (decision 40).
    pub(crate) fn device_name(&self, principal: &Principal) -> Option<String> {
        let device = self.device_behind(principal)?;
        let devices = self.devices.read().unwrap_or_else(PoisonError::into_inner);
        devices.get(&device.id).map(|held| held.name.clone())
    }

    /// The device that `principal` is, or that opened the guest
    /// `principal` is, while that guest is open: whoever acts for a device
    /// is bounded as the device is (decision 40).
    pub(crate) fn device_behind(&self, principal: &Principal) -> Option<Principal> {
        let device = match principal.kind {
            PrincipalKind::Device => principal.clone(),
            PrincipalKind::Guest => self.opener_of(&principal.id)?,
            _ => return None,
        };
        (device.kind == PrincipalKind::Device).then_some(device)
    }

    /// The mounted sources a device may be given now (decision 40), of
    /// the sources a request sees. To read: every one but `main`, which a
    /// device reads always, and but one known to touch machine state. To
    /// write documents in: of those, every one but one known to touch
    /// `main`. A source whose root is not open cannot be told, and is among
    /// both: `mint_device` gives none of it until its root is open and told.
    pub(crate) fn device_folders(&self, sources: &[Source]) -> DeviceFolders {
        let told = |s: &&Source, touches: &dyn Fn(&Root) -> bool| {
            !s.root.as_ref().is_some_and(|root| touches(root))
        };
        let read: Vec<&Source> = sources
            .iter()
            .filter(|s| !s.id.is_main())
            .filter(|s| told(s, &|root| self.touches_state(root)))
            .collect();
        DeviceFolders {
            documents: read
                .iter()
                .filter(|s| told(s, &|root| self.touches_main(root)))
                .map(|s| s.id.clone())
                .collect(),
            read: read.iter().map(|s| s.id.clone()).collect(),
        }
    }

    /// Whether documents can be given now in the mounted source `id` names,
    /// of `sources`: a walk sees it whole, and it is not itself a folder
    /// documents leave out, so `mint_device` would mint the grant. A
    /// source whose root is not open cannot be told, and counts, as in
    /// `device_folders`. `devices.set` asks it of a folder a device is
    /// newly given documents in: one that could never be written is
    /// refused there, where the user sees it, and not walked to its bounds
    /// at every hello for nothing.
    pub(crate) fn documents_fit(&self, ctx: &Ctx, sources: &[Source], id: &str) -> bool {
        let source = sources.iter().find(|s| names(id, &s.id));
        source
            .and_then(|s| s.root.as_ref().map(|root| (s, root)))
            .is_none_or(|(s, root)| documents_grant(ctx, &s.id, root).is_some())
    }

    /// Whether the folder at `root` is machine state, lies in it, or holds
    /// it where a Ref reaches: a device given such a folder would read
    /// what history keeps and the settings files, which no method gives a
    /// device. Machine state below a hidden name is out of every Ref's
    /// reach, and does not count. A path the system does not report counts,
    /// so what cannot be told is not given.
    fn touches_state(&self, root: &Root) -> bool {
        let Some(state) = &self.state else {
            return false;
        };
        touches(root, state)
    }

    /// Whether the folder at `root` is the workspace, lies in it, or holds
    /// it where a Ref reaches (decision 40): documents
    /// given in such a folder would write the workspace's files past the
    /// workspace's own switch and what it leaves out — a file at its top,
    /// or one in an app's folder the folder lies in. A workspace that is
    /// not open touches nothing; a path the system does not report counts.
    fn touches_main(&self, root: &Root) -> bool {
        let sources = self.snapshot();
        let main = sources
            .iter()
            .find(|s| s.id.is_main())
            .and_then(|s| s.root.as_ref());
        main.is_some_and(|main| touches(root, main))
    }

    /// What the device `principal` holds, as `core.hello` tells it.
    pub(crate) fn held_device(&self, principal: &Principal) -> Option<CoreHelloResultDevice> {
        let devices = self.devices.read().unwrap_or_else(PoisonError::into_inner);
        let held = devices.get(&principal.id)?;
        Some(CoreHelloResultDevice {
            apps: held.apps.iter().map(ToString::to_string).collect(),
            document_sources: Some(
                held.document_sources
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<String>>(),
            )
            .filter(|held| !held.is_empty()),
            documents: held.documents,
            id: principal.id.clone(),
            name: held.name.clone(),
        })
    }
}

/// The mounted sources a device may be given now, as `device_folders`
/// tells them.
pub(crate) struct DeviceFolders {
    /// To read, list, and watch.
    pub(crate) read: Vec<SourceId>,
    /// To write documents in: of `read`.
    pub(crate) documents: Vec<SourceId>,
}

/// Whether the folder at `root` is the folder at `other`, lies in it, or
/// holds it where a Ref reaches. A path the system does not report counts.
fn touches(root: &Root, other: &Root) -> bool {
    let (Ok(folder), Ok(other)) = (root.real_path(), other.real_path()) else {
        return true;
    };
    let inside = folder
        .strip_prefix(other.as_slice())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/") || other.ends_with(b"/"));
    inside || crate::fsroot::rel_below(&folder, &other).is_some()
}

/// What tells that `devices.json`, or `consents.json`, changed: its size and modification
/// time, its inode, which every write of artidir's changes since it
/// replaces the file by a rename, and its change time, which the system
/// sets at every change, its times included, and no program can set.
/// Not seen until the next change, each in the same tick of the system's
/// clock as the write last read: a write in place that keeps the size;
/// and, on a file system that gives a freed inode at once to the next
/// file, two writes of the same size, the second given back the inode of
/// the file last read, which the first freed. `serve` also reads the
/// whole record each second and compares what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    size: u64,
    modified: Option<SystemTime>,
    identity: (u64, u64),
    changed: (i64, i64),
}

fn stamp_of(ctx: &Ctx, state: &Root, file: &str) -> Option<Stamp> {
    let rel = Rel::parse(file).ok()?;
    state.stat(ctx, &rel).ok().map(|m| Stamp {
        size: m.size,
        modified: m.modified,
        identity: m.identity,
        changed: m.changed,
    })
}

/// The file as written: every field the specification names, and no other.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u64,
    #[serde(default)]
    on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reach: Option<Reach>,
    #[serde(default)]
    devices: Vec<Device>,
}

impl Default for File {
    fn default() -> File {
        File {
            version: 1,
            on: false,
            port: None,
            reach: None,
            devices: Vec::new(),
        }
    }
}

/// How the user's devices reach this Mac: the name or address they use
/// for it, and the port the user's carrier forwards to the listener. Only
/// the pairing link carries it (`spec/cli.md` §5); nothing reads it to
/// decide anything.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reach {
    host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    port: Option<u64>,
}

impl Reach {
    /// `wanted` when it keeps the rules of `spec/refs-and-storage.md` §6;
    /// else the pointer below `/devices/reach` it breaks, and why.
    fn of(wanted: &DevicesReach) -> Result<Reach, (&'static str, &'static str)> {
        if !reach_host(&wanted.host) {
            return Err((
                "host",
                "1 to 253 letters, digits, '.', '-', and ':', an IPv6 address without brackets",
            ));
        }
        if wanted.port.is_some_and(|p| !(1..=65535).contains(&p)) {
            return Err(("port", "not a port from 1 to 65535"));
        }
        Ok(Reach {
            host: wanted.host.clone(),
            port: wanted.port,
        })
    }

    fn shown(&self) -> DevicesReach {
        DevicesReach {
            host: self.host.clone(),
            port: self.port,
        }
    }
}

/// Whether `host` names this Mac as the link may carry it: 1 to 253 ASCII
/// letters, digits, `.`, `-`, and `:` — a DNS name, an IPv4 address, or
/// an IPv6 address without brackets — so nothing in it moves or hides
/// text, or ends the link's query value.
fn reach_host(host: &str) -> bool {
    (1..=253).contains(&host.len())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Device {
    id: String,
    name: String,
    secret: String,
    /// Written only when it is so, as `sources` is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    everything: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    apps: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    documents: bool,
    /// Written only when it names one, so a file that gives no device a
    /// folder is one an earlier version of artidir still reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<String>,
    /// Of `sources`, those it may write documents in. Written only when
    /// it names one, as `sources` is.
    #[serde(
        default,
        rename = "documentSources",
        skip_serializing_if = "Vec::is_empty"
    )]
    document_sources: Vec<String>,
}

/// Takes every write away from every device — its apps and its documents
/// — when `source.setMain` makes another folder the workspace
/// (`spec/capabilities.md` §5): a device's apps are `main:` Refs, which
/// would follow their paths into the new folder's files, and its documents
/// were given in the old folder. Each device's record changes, so its
/// connection ends. A device given everything keeps that, which names no
/// file: it is a window, and follows the workspace as the Mac's does. An
/// absent file stays absent; one that does not parse
/// is refused and left as it is, as the other records `main:` keys are.
pub(crate) fn forget_writes(ctx: &Ctx, state: &Root) -> Result<(), SettingsError> {
    if prefs::load::<File>(ctx, state, DEVICES)?.is_none() {
        return Ok(());
    }
    prefs::update(ctx, state, DEVICES, |file: &mut File| {
        for device in &mut file.devices {
            device.apps.clear();
            device.documents = false;
        }
    })?;
    Ok(())
}

/// Takes the mounted source `source` away from every device that was
/// given it, to read and to write documents in
/// (`spec/refs-and-storage.md` §1): `source.unmount` calls it
/// before the source goes, and `source.mount` for an id it just took, so a
/// folder mounted later under the same id is no device's until the user
/// gives it. Each such device's record changes, so its connection ends.
/// Nothing is written when no record names it. An absent file stays
/// absent, and one that does not parse is left as it is: it authenticates
/// no one, so it gives no folder.
pub(crate) fn forget_source(
    ctx: &Ctx,
    state: &Root,
    source: &SourceId,
) -> Result<(), SettingsError> {
    let named = |device: &Device| {
        let named = |ids: &[String]| ids.iter().any(|id| names(id, source));
        named(&device.sources) || named(&device.document_sources)
    };
    match prefs::load::<File>(ctx, state, DEVICES) {
        Ok(Some((file, _))) if file.devices.iter().any(named) => {}
        Ok(_) | Err(SettingsError::Invalid) => return Ok(()),
        Err(error) => return Err(error),
    }
    prefs::update(ctx, state, DEVICES, |file: &mut File| {
        for device in &mut file.devices {
            device.sources.retain(|id| !names(id, source));
            device.document_sources.retain(|id| !names(id, source));
        }
    })?;
    Ok(())
}

/// A name a device may have, as the user gave it: trimmed, not empty, at
/// most `WriterNameMaxBytes`, and with none of [`refused_in_a_name`],
/// since history shows it as `by`.
pub(crate) fn device_name(text: &str) -> Option<String> {
    let name = text.trim();
    let clean = !name.is_empty()
        && name.len() <= limits::as_usize::WRITER_NAME_MAX_BYTES
        && !name.chars().any(refused_in_a_name);
    clean.then(|| name.to_owned())
}

/// Whether a device's name may not hold `c`
/// (`spec/refs-and-storage.md` §6):
/// a control character, U+2028 or U+2029, a bidirectional
/// mark, embedding, override, or isolate, or the invisible U+00AD, U+200B,
/// U+2060 to U+2064, or U+FEFF. The rule that shows text a person reads
/// (`report::judged`) also writes out a variation selector, a tag, or a
/// filler where it means nothing, which a name the user gave may carry;
/// `devices.json` is taken whole, so refusing it would cost every device
/// its access. Wherever the name is shown, it is shown by that rule.
fn refused_in_a_name(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}'
                | '\u{2029}'
                | '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{00ad}'
                | '\u{200b}'
                | '\u{2060}'..='\u{2064}'
                | '\u{feff}'
        )
}

/// Why a device may not be given the name `name`, which `device_name`
/// made, beside devices named `others` (decision 40):
/// history would keep it as nothing, or match it to one of
/// theirs (`history::name_key`), so a reader could not tell which device
/// wrote. Asked when a device is added or renamed, never when the file is
/// read, so a file that holds such a name from before is still taken
/// whole.
fn named_apart<'a>(
    name: &str,
    mut others: impl Iterator<Item = &'a str>,
) -> Result<(), &'static str> {
    let Some(key) = crate::history::name_key(name) else {
        return Err("nothing a person reads: the rule that shows text writes out every character");
    };
    if others.any(|other| crate::history::name_key(other).as_ref() == Some(&key)) {
        return Err("another device's name, as history matches names");
    }
    Ok(())
}

/// `devices.json` as the shell manages it (`spec/api.md` §3): the file whole,
/// taken only when it keeps every rule, so a change to it keeps each
/// device's digest as it is.
#[derive(Clone, Serialize)]
#[serde(transparent)]
pub(crate) struct Managed(File);

/// Why a change the shell asked for is refused: where in its params, and
/// why.
pub(crate) struct Refused {
    pub(crate) pointer: String,
    pub(crate) why: &'static str,
}

fn refused(pointer: String, why: &'static str) -> Refused {
    Refused { pointer, why }
}

impl Managed {
    /// No device, and the listener off: the file while it is absent.
    pub(crate) fn empty() -> Managed {
        Managed(File::default())
    }

    /// The file `bytes` hold, when it keeps every rule of
    /// `spec/refs-and-storage.md` §6.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Managed> {
        let file: File = serde_json::from_slice(bytes).ok()?;
        valid(&file)?;
        Some(Managed(file))
    }

    /// What the shell is shown: every field but the digests. Of the
    /// sources a device's record names, those among `folders`, the mounted
    /// sources a device may be given now: an id that names none is not
    /// shown, so the shell never sends it back. Of those it names for
    /// documents, each that is shown among its sources and may be given
    /// documents now: what `set` would refuse is not shown.
    pub(crate) fn shown(&self, folders: &DeviceFolders) -> Devices {
        let among = |ids: &[String], of: &[SourceId]| -> Option<Vec<String>> {
            Some(
                ids.iter()
                    .filter(|id| of.iter().any(|f| names(id, f)))
                    .cloned()
                    .collect::<Vec<String>>(),
            )
            .filter(|given| !given.is_empty())
        };
        Devices {
            version: 1,
            on: self.0.on,
            port: self.0.port,
            reach: self.0.reach.as_ref().map(Reach::shown),
            devices: self
                .0
                .devices
                .iter()
                .map(|d| DevicesDevice {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    everything: d.everything.then_some(true),
                    apps: (!d.apps.is_empty()).then(|| d.apps.clone()),
                    documents: d.documents.then_some(true),
                    sources: among(&d.sources, &folders.read),
                    document_sources: among(
                        &d.document_sources
                            .iter()
                            .filter(|id| d.sources.contains(id))
                            .cloned()
                            .collect::<Vec<String>>(),
                        &folders.documents,
                    ),
                })
                .collect(),
        }
    }

    /// Adds a device named `name`, which `device_name` made, holding
    /// everything or nothing but `main` to read: a new id and
    /// a new secret, 32 bytes from the system's random source, of which
    /// the file keeps only the digest. Returns its id and its secret, which
    /// nothing keeps. None when the system gave no random bytes.
    pub(crate) fn add(&mut self, name: String, everything: bool) -> Option<(String, String)> {
        let id = loop {
            let id = format!("d-{}", hex(&random_bytes::<8>().ok()?));
            if self.0.devices.iter().all(|d| d.id != id) {
                break id;
            }
        };
        let secret = hex(&random_bytes::<32>().ok()?);
        self.0.devices.push(Device {
            id: id.clone(),
            name,
            secret: secret_digest(&secret),
            everything,
            apps: Vec::new(),
            documents: false,
            sources: Vec::new(),
            document_sources: Vec::new(),
        });
        Some((id, secret))
    }

    /// Why a device added now may not be named `name`, which
    /// `device_name` made: history would keep it as nothing, or a
    /// device's name this file holds has its key (`named_apart`).
    pub(crate) fn names_apart(&self, name: &str) -> Result<(), &'static str> {
        named_apart(name, self.0.devices.iter().map(|d| d.name.as_str()))
    }

    /// Whether it holds a device with the id `id`.
    pub(crate) fn holds(&self, id: &str) -> bool {
        self.0.devices.iter().any(|d| d.id == id)
    }

    /// Gives the device `id` a new secret, 32 bytes from the system's
    /// random source, whose digest the file keeps in place of the old one;
    /// its id, name, apps, documents, and sources, those for documents
    /// among them, stay. Returns the secret, which
    /// nothing keeps. None when it holds no such device, or the system gave
    /// no random bytes.
    pub(crate) fn renew(&mut self, id: &str) -> Option<String> {
        let device = self.0.devices.iter_mut().find(|d| d.id == id)?;
        let secret = hex(&random_bytes::<32>().ok()?);
        device.secret = secret_digest(&secret);
        Some(secret)
    }

    /// How many devices it holds.
    pub(crate) fn len(&self) -> usize {
        self.0.devices.len()
    }

    /// The file `wanted` asks for: the listener on or off, its port, and
    /// each device it names by an id this file holds, renamed, with its
    /// apps, documents, and sources; a device it leaves out is removed.
    /// Each keeps its digest; none is added. A device it renames takes a
    /// name whose key no other device's in the file it asks for has
    /// (`named_apart`); a name kept as it was is not asked again. A source
    /// it names is one of `folders`, the mounted sources a device may be
    /// given now: an id that names none would give a folder mounted later
    /// under it. A source it names for documents is one the same device is
    /// given to read, and one that may be given documents; one the device
    /// did not hold documents in before is also one `fits` says documents
    /// can be given in now. A folder it held them in is not asked again,
    /// so a folder that grew stops no other change: `mint_device` gives
    /// none of it.
    pub(crate) fn set(
        &self,
        wanted: &Devices,
        folders: &DeviceFolders,
        fits: &dyn Fn(&str) -> bool,
    ) -> Result<Managed, Refused> {
        if wanted.version != 1 {
            return Err(refused("/devices/version".into(), "not 1"));
        }
        let port = match wanted.port {
            Some(port) => Some(
                u16::try_from(port)
                    .ok()
                    .filter(|p| *p >= 1024)
                    .map(u64::from)
                    .ok_or_else(|| {
                        refused("/devices/port".into(), "not a port from 1024 to 65535")
                    })?,
            ),
            None => None,
        };
        let reach = wanted
            .reach
            .as_ref()
            .map(Reach::of)
            .transpose()
            .map_err(|(at, why)| refused(format!("/devices/reach/{at}"), why))?;
        if wanted.devices.len() > limits::as_usize::DEVICES_MAX {
            return Err(refused(
                "/devices/devices".into(),
                "more than DevicesMax devices",
            ));
        }
        let mut ids = HashSet::new();
        let mut devices = Vec::new();
        let mut renamed = Vec::new();
        for (i, device) in wanted.devices.iter().enumerate() {
            let at = format!("/devices/devices/{i}");
            let kept = self
                .0
                .devices
                .iter()
                .find(|d| d.id == device.id)
                .ok_or_else(|| {
                    refused(
                        format!("{at}/id"),
                        "no device has this id; devices.add adds one",
                    )
                })?;
            if !ids.insert(device.id.as_str()) {
                return Err(refused(format!("{at}/id"), "a device named twice"));
            }
            let name = device_name(&device.name).ok_or_else(|| {
                refused(
                    format!("{at}/name"),
                    "empty, longer than WriterNameMaxBytes, or with a character that moves or hides text",
                )
            })?;
            let mut apps: Vec<String> = Vec::new();
            for (j, app) in device.apps.iter().flatten().enumerate() {
                let app = Ref::parse_known(app, |id| *id == SourceId::main())
                    .map_err(|_| refused(format!("{at}/apps/{j}"), "not a Ref in main"))?
                    .to_string();
                if !apps.contains(&app) {
                    apps.push(app);
                }
            }
            let mut sources: Vec<String> = Vec::new();
            for (j, source) in device.sources.iter().flatten().enumerate() {
                if !folders.read.iter().any(|f| names(source, f)) {
                    return Err(refused(
                        format!("{at}/sources/{j}"),
                        "not a folder added to artidir now, or one that holds artidir's own state",
                    ));
                }
                if !sources.contains(source) {
                    sources.push(source.clone());
                }
            }
            let mut document_sources: Vec<String> = Vec::new();
            for (j, source) in device.document_sources.iter().flatten().enumerate() {
                let at = format!("{at}/documentSources/{j}");
                if !sources.contains(source) {
                    return Err(refused(at, "not a folder this device is given to read"));
                }
                if !folders.documents.iter().any(|f| names(source, f)) {
                    return Err(refused(
                        at,
                        "a folder that holds the workspace or lies in it: its documents are the workspace's",
                    ));
                }
                if !kept.document_sources.contains(source) && !fits(source) {
                    return Err(refused(
                        at,
                        "a folder a walk does not see whole (ScanMaxEntries, ScanMaxDepth), or one that is itself an app's or an agent's",
                    ));
                }
                if !document_sources.contains(source) {
                    document_sources.push(source.clone());
                }
            }
            if name != kept.name {
                renamed.push(i);
            }
            devices.push(Device {
                id: kept.id.clone(),
                name,
                secret: kept.secret.clone(),
                everything: device.everything.unwrap_or(false),
                apps,
                documents: device.documents.unwrap_or(false),
                sources,
                document_sources,
            });
        }
        for i in renamed {
            let others = devices
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, d)| d.name.as_str());
            named_apart(&devices[i].name, others)
                .map_err(|why| refused(format!("/devices/devices/{i}/name"), why))?;
        }
        Ok(Managed(File {
            version: 1,
            on: wanted.on,
            port,
            reach,
            devices,
        }))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The settings in the file; nothing while it is absent, too large, or
/// not valid.
fn read(ctx: &Ctx, state: &Root) -> DeviceSettings {
    let Ok(rel) = Rel::parse(DEVICES) else {
        return DeviceSettings::default();
    };
    let Ok(read) = store::read(ctx, state, &rel, limits::SETTINGS, &|_| true) else {
        return DeviceSettings::default();
    };
    serde_json::from_slice::<File>(&read.bytes)
        .ok()
        .and_then(|file| valid(&file))
        .unwrap_or_default()
}

/// The settings a file holds, when it keeps every rule of
/// `spec/refs-and-storage.md` §6.
fn valid(file: &File) -> Option<DeviceSettings> {
    if file.version != 1 || file.devices.len() > limits::as_usize::DEVICES_MAX {
        return None;
    }
    let port = match file.port {
        Some(port) => Some(u16::try_from(port).ok().filter(|p| *p >= 1024)?),
        None => None,
    };
    if let Some(reach) = &file.reach
        && Reach::of(&reach.shown()).is_err()
    {
        return None;
    }
    let mut ids = HashSet::new();
    let mut digests = HashSet::new();
    let mut devices = Vec::new();
    for device in &file.devices {
        let record = record(device)?;
        if !ids.insert(record.id.clone()) || !digests.insert(record.digest) {
            return None;
        }
        devices.push(record);
    }
    Some(DeviceSettings {
        on: file.on,
        port,
        devices,
        stamp: None,
    })
}

fn record(device: &Device) -> Option<DeviceRecord> {
    let id_digits = device.id.strip_prefix("d-")?;
    if id_digits.len() != 16 || !id_digits.bytes().all(is_lower_hex) {
        return None;
    }
    if device_name(&device.name).as_deref() != Some(device.name.as_str()) {
        return None;
    }
    let hex = device.secret.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(is_lower_hex) {
        return None;
    }
    let mut digest = [0u8; 32];
    for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks(2)) {
        let text = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(text, 16).ok()?;
    }
    for app in &device.apps {
        Ref::parse_known(app, |id| *id == SourceId::main()).ok()?;
    }
    for source in device.sources.iter().chain(&device.document_sources) {
        if SourceId::parse(source).ok()?.is_main() {
            return None;
        }
    }
    Some(DeviceRecord {
        id: device.id.clone(),
        name: device.name.clone(),
        everything: device.everything,
        apps: device.apps.clone(),
        documents: device.documents,
        sources: device.sources.clone(),
        document_sources: device.document_sources.clone(),
        digest,
        sources_read: None,
    })
}

#[cfg(test)]
mod tests;
