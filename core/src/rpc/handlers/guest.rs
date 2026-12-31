//! `artifact.inspect`, `guest.open`, `guest.close`, `consent.grant`,
//! `consent.revoke`, `consent.bind`, `consent.unbind`,
//! `consent.bindDatabase`, `consent.unbindDatabase`, `consent.catalog`,
//! `app.entry`, and `core.contract` (`spec/api.md` §3):
//! what an artifact is, and apps as guests under their contracts
//! (`spec/capabilities.md` §4).

use super::cards::cards_filling;
use super::catalog::{issue, kind, state};
use super::settings::settings_error;
use super::{
    BRIDGE_VERSIONS, FORMAT_VERSIONS, Result, allow, fs_error, limits_by_name, open_source, past,
    store_error,
};
use crate::catalog::{self, ArtifactKind, FileKind, Folder};
use crate::fsroot::{Bounds, EntryKind, FsError, Unlisted};
use crate::fsroot::{Kind as FsKind, Meta, OpenDir, Root};
use crate::guest::{self, AppContract, Consent, DatabaseState, FolderState, Holds, Host, Writes};
use crate::history::{At, Was};
use crate::limits::as_usize;
use crate::limits::{self, MCP_READ_MAX_BYTES, READ_MAX_BYTES};
use crate::manifest::{ICON_SHAPES, ICONS, SQLITE_HEADER};
use crate::policy::{self, Bound, Op, OpSet, Principal, PrincipalKind};
use crate::prefs::{self, Binding, CONSENTS, Consents, DatabaseBinding};
use crate::refs::{Ref, Rel, SourceId};
use crate::rpc::api::{
    API_VERSION, AppEntryParams, AppEntryResult, AppStateParams, ArtifactInspectParams,
    ArtifactInspectResult, ArtifactInspectResultManifest, ArtifactRevealParams,
    ArtifactRevealResult, ConsentBindDatabaseParams, ConsentBindDatabaseResult,
    ConsentBindKeyParams, ConsentBindKeyResult, ConsentBindParams, ConsentBindResult,
    ConsentCatalogParams, ConsentCatalogResult, ConsentGrantParams, ConsentGrantResult,
    ConsentRevokeParams, ConsentRevokeResult, ConsentUnbindDatabaseParams,
    ConsentUnbindDatabaseResult, ConsentUnbindKeyParams, ConsentUnbindKeyResult,
    ConsentUnbindParams, ConsentUnbindResult, Contract, ContractCatalogItem,
    ContractCatalogItemConsent, ContractCatalogItemRefused, ContractData, ContractDatabase,
    ContractDatabaseConsent, ContractFolder, ContractFolderConsent, ContractFolderWrite,
    ContractKey, ContractKeyConsent, ContractKeyRefused, ContractNetwork, ContractNetworkConsent,
    ContractSchema, ContractSchemaState, CoreContractResult, DataState, GuestCloseParams,
    GuestCloseResult, GuestFolderParams, GuestFolderResult, GuestKeyParams, GuestKeyResult,
    GuestOpenParams, GuestOpenResult, GuestOpenResultEntry, GuestOpenResultPast, InitialState,
    InitialStateCatalogItem, InitialStateDatabase, InitialStateFile, InitialStateFolder,
    InitialStateKey, Kind, ManifestState,
};
use crate::rpc::codec::rfc3339;
use crate::rpc::dispatch::{Call, Past, reply};
use crate::rpc::error::{RpcError, Why};
use crate::schema;
use crate::scope::fold;
use crate::store::{self, Allow, StoreError};
use serde_json::value::RawValue;
use std::path::Path;
use std::sync::Arc;

/// What an artifact at a Ref is, opened and classified.
pub(super) enum Opened {
    File(Ref),
    Folder(Box<Folder>),
}

/// Opens what `target` names and checks that the caller may `op` it as
/// opened, after in-root symlinks.
pub(super) fn open_artifact(call: &Call<'_>, root: &Root, target: &Ref, op: Op) -> Result<Opened> {
    open_artifact_meta(call, root, target, op).map(|(opened, _)| opened)
}

/// `open_artifact`, with the metadata of what it opened.
fn open_artifact_meta(
    call: &Call<'_>,
    root: &Root,
    target: &Ref,
    op: Op,
) -> Result<(Opened, Meta)> {
    let meta = root
        .stat(call.ctx, target.rel())
        .map_err(|e| fs_error(call, e, Some(target), op))?;
    policy::check(call.capability, op, &meta.resolved).map_err(|_| call.refused(target, op))?;
    let opened = match meta.kind {
        FsKind::File => Opened::File(meta.resolved.clone()),
        FsKind::Folder => catalog::folder(call.ctx, root, target.rel())
            .map(|f| Opened::Folder(Box::new(f)))
            .map_err(|e| fs_error(call, e, Some(target), op))?,
    };
    Ok((opened, meta))
}

/// `artifact.reveal`: asks the host's system to show what `ref` opens —
/// the path it resolves to after in-root symlinks, as any read opens it —
/// in the file manager, or in the application `app` names. The reply
/// carries nothing, so no native path crosses the channel.
pub(super) fn artifact_reveal(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ArtifactRevealParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let Some(reveal) = &call.dispatcher.reveal else {
        return Err(RpcError::unsupported(
            "this host cannot show files outside artidir",
        ));
    };
    let (root, path) = open_source(call, &target)?;
    let meta = root
        .stat(call.ctx, target.rel())
        .map_err(|e| fs_error(call, e, Some(&target), Op::Read))?;
    policy::check(call.capability, Op::Read, &meta.resolved)
        .map_err(|_| RpcError::forbidden(Some(&target), Some(Op::Read)))?;
    let rel = meta.resolved.rel();
    let native = if rel.is_root() {
        path.to_owned()
    } else {
        path.join(rel.as_str())
    };
    reveal(&native, params.app.as_deref())
        .map_err(|_| RpcError::unsupported("the system could not show it"))?;
    reply(&ArtifactRevealResult {})
}

/// Opens the app at `target`; anything else is `unsupported`.
pub(super) fn open_app(call: &Call<'_>, root: &Root, target: &Ref, op: Op) -> Result<Folder> {
    match open_artifact(call, root, target, op)? {
        Opened::Folder(folder) if folder.is_app() => Ok(*folder),
        _ => Err(RpcError::unsupported("not an app")),
    }
}

/// The consent records, when machine state keeps them; none if they
/// cannot be read, so no network is granted.
pub(super) fn consents(call: &Call<'_>) -> Option<Consents> {
    let state = call.dispatcher.state.as_ref()?;
    prefs::load::<Consents>(call.ctx, state, CONSENTS)
        .ok()
        .flatten()
        .map(|(consents, _)| consents)
}

/// What the app `folder` holds, which its contract is shown with.
pub(super) fn app_holds(
    call: &Call<'_>,
    root: &Arc<Root>,
    folder: &Folder,
    target: &Ref,
) -> Result<Holds> {
    guest::holds(call.ctx, root, folder).map_err(|e| fs_error(call, e, Some(target), Op::Read))
}

/// The contract of the app `folder`. Reading it on this machine ends each
/// binding of the app that no longer holds (`end_dropped`).
pub(super) fn app_contract(
    call: &Call<'_>,
    root: &Arc<Root>,
    folder: &Folder,
    target: &Ref,
) -> Result<AppContract> {
    let consents = consents(call);
    let mut contract = guest::contract(
        call.ctx,
        root,
        folder,
        consents.as_ref(),
        given_at(call, target),
    )
    .map_err(|e| fs_error(call, e, Some(target), Op::Read))?;
    // Another source may reach the app's folder too, in an app's `data/`
    // of its own, or be a folder inside it that its page lies in, where
    // neither a mount nor a table can tell: a folder moved on disk since a
    // table opened it, or a bind mount. Only a list asked for needs it
    // judged, or a key.
    if contract.judges_page() && contract.refused.is_none_or(|r| r > guest::Refused::Source) {
        let others: Vec<&Root> = call
            .sources
            .iter()
            .filter(|source| &source.id != root.source())
            .filter_map(|source| source.root.as_deref())
            .collect();
        let judged = |e| fs_error(call, e, Some(target), Op::Read);
        match guest::in_data_around(call.ctx, root, &contract, &others).map_err(judged)? {
            guest::Across::Clear => {
                match guest::in_source_within(call.ctx, root, &contract, &others).map_err(judged)? {
                    guest::Across::Clear => {}
                    found => contract.refuse(guest::Refused::Source, found == guest::Across::There),
                }
            }
            found => contract.refuse(guest::Refused::Data, found == guest::Across::There),
        }
    }
    if call.dispatcher.device_behind(call.principal).is_some() {
        // A device holds the contract bounded, and so does each guest it
        // opens, whichever of them asks; neither changes a record of the
        // Mac's (decision 40).
        let holds = |op: Op, at: &Ref| policy::check(call.capability, op, at).is_ok();
        let writes = holds(Op::Write, &contract.data)
            || call
                .dispatcher
                .join_device(call.ctx, call.principal, root, &contract.app);
        return Ok(contract.for_device(writes, |folder| holds(Op::Read, folder)));
    }
    if let Some(consents) = &consents {
        end_dropped(call, folder, &contract, consents);
    }
    Ok(contract)
}

/// The folder the source `id` is in the sources this request sees.
fn folder_of<'c>(call: &Call<'c>, id: &SourceId) -> Option<&'c Path> {
    call.sources
        .iter()
        .find(|s| &s.id == id)
        .map(|s| s.path.as_path())
}

/// The folders `main` and the source of the app at `app` are in the
/// sources this request sees, which a list the user gives is given for,
/// and read against.
fn given_at<'c>(call: &Call<'c>, app: &Ref) -> Option<prefs::GivenAt<'c>> {
    Some(prefs::GivenAt {
        main: folder_of(call, &SourceId::main())?,
        source: folder_of(call, app.source())?,
    })
}

/// Whether the app's binding for `name` still holds: a manifest read and
/// valid that does not ask for the name ends it, so a request removed and
/// added again is asked again; a manifest missing or not valid asks for
/// nothing and ends nothing, so one half written never costs the user a
/// folder they chose (`spec/capabilities.md` §5).
fn holds(folder: &Folder, contract: &AppContract, name: &str) -> bool {
    folder.manifest().state != crate::manifest::State::Valid
        || contract.folders.iter().any(|f| f.name == name)
}

/// Whether the user's answer to the writing the binding's request asked for
/// still holds, as `holds` judges the binding: a valid manifest that no
/// longer asks to write there ends it, so one that asks again is answered
/// again.
fn write_holds(folder: &Folder, contract: &AppContract, binding: &Binding) -> bool {
    binding.write.is_none()
        || folder.manifest().state != crate::manifest::State::Valid
        || contract
            .folders
            .iter()
            .any(|f| f.name == binding.name && f.write.is_some())
}

/// Whether the app's binding for the database request `name` still holds,
/// as `holds` judges a folder's: a request that names a file of the app's
/// own now asks for no other.
fn database_holds(folder: &Folder, contract: &AppContract, name: &str) -> bool {
    folder.manifest().state != crate::manifest::State::Valid
        || contract.databases.iter().any(|d| d.name == name && !d.own)
}

/// Whether the list `given` to the app's page still holds, as `holds`
/// judges a binding: a valid manifest that no longer asks for it ends it,
/// so a request removed and added again is asked again, and so does a
/// refusal judged of where the page lies, so the list never comes back to
/// a page someone else wrote meanwhile (`spec/capabilities.md` §5). A list
/// given to another folder is not this folder's to end: back at its Ref,
/// that folder gives it again.
fn list_holds(folder: &Folder, contract: &AppContract, given: &prefs::Given) -> bool {
    given.folder.is_some_and(|f| Some(f) != contract.identity)
        || (!contract.ends
            && (folder.manifest().state != crate::manifest::State::Valid
                || contract.catalog.iter().any(|l| l.name == given.name)))
}

/// Whether the key bound to a key request still holds: a valid manifest
/// that no longer asks for it, or asks for it at another host, ends it, so
/// a request moved to another host is asked again; so does a refusal
/// judged of where the page lies, as it ends a list
/// (`spec/capabilities.md` §5).
fn key_holds(folder: &Folder, contract: &AppContract, binding: &prefs::KeyBinding) -> bool {
    !contract.ends
        && (folder.manifest().state != crate::manifest::State::Valid
            || contract
                .keys
                .iter()
                .any(|k| k.name == binding.name && k.host == binding.host))
}

/// Ends the bindings, and the lists, of the app that no longer hold. The
/// record is written only then, and one that cannot be written now is left
/// for the next read: reading a contract never fails for it.
fn end_dropped(call: &Call<'_>, folder: &Folder, contract: &AppContract, consents: &Consents) {
    let app = contract.app.to_string();
    let ends = consents.consents.iter().filter(|c| c.app == app).any(|c| {
        (c.held_for(contract.identity)
            && (c
                .folders
                .iter()
                .any(|b| !holds(folder, contract, &b.name) || !write_holds(folder, contract, b))
                || c.databases
                    .iter()
                    .any(|b| !database_holds(folder, contract, &b.name))
                || c.keys.iter().any(|k| !key_holds(folder, contract, k))))
            || c.catalog.iter().any(|g| !list_holds(folder, contract, g))
    });
    let Some(state) = call.dispatcher.state.as_ref().filter(|_| ends) else {
        return;
    };
    let _ = prefs::update(call.ctx, state, CONSENTS, |consents: &mut Consents| {
        consents.change(&app, |record| keep_holding(record, folder, contract));
    });
}

/// Leaves in `record` what still holds for the app `folder`. What was
/// given to another folder at the app's Ref is not this folder's manifest
/// to end: back at its Ref, that folder has it again.
fn keep_holding(record: &mut prefs::Consent, folder: &Folder, contract: &AppContract) {
    if record.held_for(contract.identity) {
        record.folders.retain(|b| holds(folder, contract, &b.name));
        for binding in &mut record.folders {
            if !write_holds(folder, contract, binding) {
                binding.write = None;
            }
        }
        record
            .databases
            .retain(|b| database_holds(folder, contract, &b.name));
        record.keys.retain(|k| key_holds(folder, contract, k));
    }
    record.catalog.retain(|g| list_holds(folder, contract, g));
}

/// What `guest.open` runs.
enum Guest {
    App(Box<AppContract>),
    Page(Ref),
}

/// Whether `target` names a folder, or a file, this caller may read: what
/// a request's `suggest` must do before it is offered.
fn is_there(call: &Call<'_>, target: &Ref, kind: FsKind) -> bool {
    let Ok((root, _)) = open_source(call, target) else {
        return false;
    };
    root.stat(call.ctx, target.rel()).is_ok_and(|meta| {
        meta.kind == kind && policy::check(call.capability, Op::Read, &meta.resolved).is_ok()
    })
}

/// A folder request as the contract gives it (`spec/api.md` §3): the
/// bound folder to the shell, and to a device, which reads there itself —
/// never to a guest — and the manifest's hint only while it names a
/// folder the caller may read here.
fn api_folder(call: &Call<'_>, state: &FolderState) -> ContractFolder {
    let told = matches!(
        call.principal.kind,
        PrincipalKind::Shell | PrincipalKind::Device
    );
    ContractFolder {
        consent: if state.bound.is_some() {
            ContractFolderConsent::Granted
        } else {
            ContractFolderConsent::Required
        },
        desc: state.desc.clone(),
        folder: state
            .bound
            .as_ref()
            .filter(|_| told)
            .map(ToString::to_string),
        name: state.name.clone(),
        suggest: state
            .suggest
            .as_ref()
            .filter(|suggest| is_there(call, suggest, FsKind::Folder))
            .map(ToString::to_string),
        write: state.write.map(|write| match write {
            Writes::Required => ContractFolderWrite::Required,
            Writes::Declined => ContractFolderWrite::Declined,
            Writes::Granted => ContractFolderWrite::Granted,
        }),
    }
}

/// A database request as the contract gives it (`spec/api.md` §3): its
/// file told, and its hint, as a folder request's are.
fn api_database(call: &Call<'_>, state: &DatabaseState) -> ContractDatabase {
    let told = matches!(
        call.principal.kind,
        PrincipalKind::Shell | PrincipalKind::Device
    );
    ContractDatabase {
        consent: match (state.own, &state.file) {
            (true, _) => ContractDatabaseConsent::NotNeeded,
            (false, Some(_)) => ContractDatabaseConsent::Granted,
            (false, None) => ContractDatabaseConsent::Required,
        },
        desc: state.desc.clone(),
        file: state
            .file
            .as_ref()
            .filter(|_| told)
            .map(ToString::to_string),
        name: state.name.clone(),
        suggest: state
            .suggest
            .as_ref()
            .filter(|suggest| is_there(call, suggest, FsKind::File))
            .map(ToString::to_string),
    }
}

/// A key request as the contract gives it (`spec/api.md` §3): the user's
/// name for the key bound to it to the shell alone.
fn api_key(call: &Call<'_>, contract: &AppContract, key: &guest::KeyState) -> ContractKey {
    let shell = call.principal.kind == PrincipalKind::Shell;
    ContractKey {
        consent: if key.bound.is_some() {
            ContractKeyConsent::Granted
        } else {
            ContractKeyConsent::Required
        },
        desc: key.desc.clone(),
        host: key.host.clone(),
        key: key.bound.clone().filter(|_| shell),
        name: key.name.clone(),
        refused: contract.refused.map(|why| match why {
            guest::Refused::Link => ContractKeyRefused::Link,
            guest::Refused::Data => ContractKeyRefused::Data,
            guest::Refused::Source => ContractKeyRefused::Source,
            guest::Refused::Identity => ContractKeyRefused::Identity,
        }),
    }
}

/// An app's contract as the API's `Contract`, for this caller.
pub(super) fn api_contract(call: &Call<'_>, contract: &AppContract, holds: &Holds) -> Contract {
    Contract {
        catalog: (!contract.catalog.is_empty()).then(|| {
            contract
                .catalog
                .iter()
                .map(|list| ContractCatalogItem {
                    consent: if list.granted {
                        ContractCatalogItemConsent::Granted
                    } else {
                        ContractCatalogItemConsent::Required
                    },
                    desc: list.desc.clone(),
                    name: list.name.to_owned(),
                    refused: contract.refused.map(|why| match why {
                        guest::Refused::Link => ContractCatalogItemRefused::Link,
                        guest::Refused::Data => ContractCatalogItemRefused::Data,
                        guest::Refused::Source => ContractCatalogItemRefused::Source,
                        guest::Refused::Identity => ContractCatalogItemRefused::Identity,
                    }),
                })
                .collect()
        }),
        folders: (!contract.folders.is_empty()).then(|| {
            contract
                .folders
                .iter()
                .map(|state| api_folder(call, state))
                .collect()
        }),
        databases: (!contract.databases.is_empty()).then(|| {
            contract
                .databases
                .iter()
                .map(|state| api_database(call, state))
                .collect()
        }),
        keys: (!contract.keys.is_empty()).then(|| {
            contract
                .keys
                .iter()
                .map(|key| api_key(call, contract, key))
                .collect()
        }),
        data: Some(ContractData {
            files: Some(holds.files),
            r#ref: contract.data.to_string(),
            truncated: Some(holds.truncated),
            writable: contract.writable,
        }),
        entry: Some(contract.entry.to_string()),
        kind: Kind::App,
        network: Some(ContractNetwork {
            consent: match contract.consent {
                Consent::NotNeeded => ContractNetworkConsent::NotNeeded,
                Consent::Required => ContractNetworkConsent::Required,
                Consent::Granted => ContractNetworkConsent::Granted,
            },
            hosts: contract.hosts.clone(),
        }),
        schemas: Some(
            holds
                .schemas
                .iter()
                .map(|s| ContractSchema {
                    r#match: s.pattern.clone(),
                    schema: s.schema.to_string(),
                    state: if s.available {
                        ContractSchemaState::Valid
                    } else {
                        ContractSchemaState::Unavailable
                    },
                })
                .collect(),
        ),
    }
}

/// A standalone page's contract: it reads itself.
fn page_contract(page: &Ref) -> Contract {
    Contract {
        catalog: None,
        folders: None,
        databases: None,
        keys: None,
        data: None,
        entry: Some(page.to_string()),
        kind: Kind::File,
        network: None,
        schemas: None,
    }
}

/// Whether `target` is a standalone page: an `.html` file, which runs as
/// a guest of its own.
pub(super) fn is_page(target: &Ref) -> bool {
    target
        .rel()
        .name()
        .is_some_and(|name| FileKind::of(name) == FileKind::Html)
}

/// `artifact.inspect`: kind, manifest, and contract; a file's size, and
/// the time a listing gives (`spec/api.md` §3: `Entry`).
pub(super) fn artifact_inspect(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ArtifactInspectParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let (root, _) = open_source(call, &target)?;
    let (opened, meta) = open_artifact_meta(call, root, &target, Op::Read)?;
    let result = match opened {
        Opened::File(resolved) => ArtifactInspectResult {
            agents: None,
            contract: is_page(&resolved).then(|| page_contract(&resolved)),
            kind: Kind::File,
            manifest: ArtifactInspectResultManifest {
                issues: Some(Vec::new()),
                normalized: None,
                revision: None,
                state: ManifestState::Absent,
            },
            modified: meta.modified.map(rfc3339),
            r#ref: params.r#ref,
            size: Some(meta.size),
        },
        Opened::Folder(folder) => {
            let (contract, agents) = if folder.is_app() {
                (
                    Some(api_contract(
                        call,
                        &app_contract(call, root, &folder, &target)?,
                        &app_holds(call, root, &folder, &target)?,
                    )),
                    Some(cards_filling(call, &target, folder.resolved())?),
                )
            } else {
                (None, None)
            };
            let manifest = folder.manifest();
            ArtifactInspectResult {
                agents,
                contract,
                kind: kind(if folder.is_app() {
                    ArtifactKind::App
                } else {
                    ArtifactKind::Folder
                }),
                manifest: ArtifactInspectResultManifest {
                    issues: Some(
                        manifest
                            .issues_for(folder.is_app())
                            .iter()
                            .map(issue)
                            .collect(),
                    ),
                    normalized: manifest.normalized(folder.is_app()),
                    revision: folder.loaded.revision.as_ref().map(ToString::to_string),
                    state: state(manifest.state),
                },
                // A folder's time is its manifest's, as a listing gives it.
                modified: folder.loaded.modified.or(meta.modified).map(rfc3339),
                r#ref: params.r#ref,
                size: None,
            }
        }
    };
    reply(&result)
}

/// `guest.open`: an app, or a standalone page, as a guest instance under
/// its contract, with its entry prepared for the guest container (the CSP
/// and the client placed) and recorded in history as seen. With `at`, a
/// guest of the past (decision 49): the contract of now, held as the past
/// holds it, the entry and the page's store as they were at that moment,
/// and nothing recorded.
pub(super) fn guest_open(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: GuestOpenParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let at = params
        .at
        .as_deref()
        .map(|text| past::moment(call, text))
        .transpose()?;
    if at.is_some() {
        past::history(call)?;
    }
    let (root, path) = open_source(call, &target)?;
    let (guest, contract) = match open_artifact(call, root, &target, Op::Read)? {
        Opened::Folder(folder) if folder.is_app() => {
            let contract = app_contract(call, root, &folder, &target)?;
            let holds = app_holds(call, root, &folder, &target)?;
            let contract = match at {
                Some(_) => contract.for_past(),
                None => contract,
            };
            let shown = api_contract(call, &contract, &holds);
            (Guest::App(Box::new(contract)), shown)
        }
        Opened::File(page) if is_page(&page) => {
            let shown = page_contract(&page);
            (Guest::Page(page), shown)
        }
        _ => return Err(RpcError::unsupported("not an app or an .html file")),
    };
    let reach = match at {
        Some(at) => Some(past::reach(call, path, &target, at)?),
        None => None,
    };
    let (entry_ref, app) = match &guest {
        Guest::App(c) => (c.entry.clone(), c.app.clone()),
        Guest::Page(page) => (page.clone(), page.clone()),
    };
    let read = match at {
        Some(at) => past::entry(call, &entry_ref, limits::READ, at)?,
        None => store::read(
            call.ctx,
            root,
            entry_ref.rel(),
            limits::READ,
            &allow(call, Op::Read),
        )
        .map_err(|e| store_error(call, e, &entry_ref, Op::Read, None))?,
    };
    if at.is_none()
        && let Some(history) = &call.dispatcher.history
    {
        history.seen(
            call.ctx,
            path,
            &read.resolved,
            &read.bytes,
            call.principal.kind,
        );
    }
    let text = String::from_utf8_lossy(&read.bytes);
    // Read before the instance is minted, so an error here leaves none
    // open, as the device's count of them would remember.
    let stored = if guest::uses_storage(&text) {
        // Read as both the caller and the guest may read (`spec/rendering.md` §2).
        Some(match &guest {
            Guest::App(contract) => {
                let own = capability(&guest, at, call.principal.clone());
                let may =
                    |r: &Ref| allow(call, Op::Read)(r) && policy::check(&own, Op::Read, r).is_ok();
                let max = limits::STORAGE_MAX_BYTES;
                match at {
                    Some(at) => past::stored(call, root, path, &contract.app, &may, max, at)?,
                    None => guest::stored(call.ctx, root, &contract.app, &may, max)
                        .map_err(|e| fs_error(call, e, Some(&target), Op::Read))?,
                }
            }
            Guest::Page(_) => guest::Stored::page(),
        })
    } else {
        None
    };
    let folder = match &guest {
        Guest::App(contract) => contract.identity,
        Guest::Page(_) => None,
    };
    let (instance, hosts) = call.dispatcher.open_guest(
        call.principal,
        |principal| capability(&guest, at, principal),
        app,
        folder,
        at.map(|at| Past {
            at,
            entry: read.resolved.clone(),
        }),
    )?;
    let mut injected = format!(
        "{}{}",
        guest::csp_meta(&hosts),
        guest::client_script(Host::Desktop)
    );
    if let Some(stored) = &stored {
        injected.push_str(&guest::storage_script(stored));
    }
    if let Some(download) = guest::download_script(&text) {
        injected.push_str(&download);
    }
    if let Some(database) = guest::database_script(&text) {
        injected.push_str(&database);
    }
    let html = guest::place(&text, &injected);
    let opened = reply(&GuestOpenResult {
        contract,
        entry: GuestOpenResultEntry {
            html,
            r#ref: read.resolved.to_string(),
            revision: Some(read.revision.to_string()),
        },
        instance: instance.clone(),
        past: at.zip(reach).map(|(at, reach)| GuestOpenResultPast {
            at: past::time(at.seconds()),
            reach: past::time(reach / 1000),
        }),
    });
    if opened.is_err() {
        call.dispatcher.close_guest(&instance);
    }
    opened
}

/// The capability of a guest under its contract: a guest of the past
/// reads and does nothing else (`guest::past_capability`).
fn capability(guest: &Guest, at: Option<At>, principal: policy::Principal) -> policy::Capability {
    match (guest, at) {
        (Guest::App(contract), Some(_)) => guest::past_capability(principal, contract),
        (Guest::App(contract), None) => guest::app_capability(principal, contract),
        (Guest::Page(page), _) => guest::page_capability(principal, page),
    }
}

/// `guest.close`: the instance's capability ends at once. A device closes
/// only an instance it opened; another id changes nothing, as an id it
/// does not hold changes nothing for `watch.unsubscribe` (decision 40).
pub(super) fn guest_close(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: GuestCloseParams = call.params()?;
    if call.principal.kind == PrincipalKind::Shell
        || call.dispatcher.opened_by(&params.instance, call.principal)
    {
        call.dispatcher.close_guest(&params.instance);
    }
    reply(&GuestCloseResult {})
}

/// `guest.folder`: the Ref of `file` in the folder the open guest
/// `instance` holds for its request `folder` now, for the shell to open
/// after the guest's folder-form `arti_open`, whose answer carries no Ref
/// (`spec/bridge.md` §4). The core alone resolves a request's name: the
/// contract the host keeps can be older than the instance.
pub(super) fn guest_folder(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: GuestFolderParams = call.params()?;
    if call.dispatcher.instance_past(&params.instance).is_some() {
        return Err(RpcError::past(None, None));
    }
    let folder = call
        .dispatcher
        .guest_folder(&params.instance, &params.folder)
        .ok_or_else(|| RpcError::forbidden(None, None))?;
    let file = Rel::parse(&params.file)
        .ok()
        .filter(|rel| !rel.is_root())
        .ok_or_else(RpcError::invalid_ref)?;
    let target = folder
        .join_rel(&file)
        .map_err(|_| RpcError::invalid_ref())?;
    reply(&GuestFolderResult {
        r#ref: target.to_string(),
    })
}

/// `guest.key`: the user's name for the key the open guest `instance` may
/// send with for its key request `name` now, and the host it is bound to,
/// for the desktop host to start `artidir-keys send` with after the
/// guest's `arti_send` (`spec/bridge.md` §4). The core reads the app's
/// contract again for it: the guest is one the desktop shell opened, from
/// the folder at its app's Ref now; the user's consent to the app's exact
/// list of hosts holds; a key is bound to the request, for this folder, at
/// the host the manifest names for it now; and that host is one the guest
/// may reach, so a key adds no reach. Anything else is `forbidden`.
pub(super) fn guest_key(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: GuestKeyParams = call.params()?;
    let refused = || RpcError::forbidden(None, None);
    // A guest of the past sends nothing (decision 49).
    if call.dispatcher.instance_past(&params.instance).is_some() {
        return Err(RpcError::past(None, None));
    }
    // A guest a device opened, or an MCP host, holds no key.
    if !call
        .dispatcher
        .opener_of(&params.instance)
        .is_some_and(|opener| opener.kind == PrincipalKind::Shell)
    {
        return Err(refused());
    }
    let guest = Principal::guest(&params.instance);
    let app = call.dispatcher.guest_app(&guest).ok_or_else(refused)?;
    let origin = call.dispatcher.guest_origin(&guest);
    let reach = call
        .dispatcher
        .guest_hosts(&params.instance)
        .ok_or_else(refused)?;
    if is_page(&app) {
        return Err(refused());
    }
    // What keeps the contract from being read now refuses too, and says
    // no more of the folder: only a request stopped says so.
    let contract = open_source(call, &app)
        .and_then(|(root, _)| {
            let folder = open_app(call, root, &app, Op::Read)?;
            app_contract(call, root, &folder, &app)
        })
        .or_else(|_| {
            call.ctx.check().map_err(RpcError::stopped)?;
            Err(refused())
        })?;
    if origin.is_none() || contract.identity != origin || contract.consent != Consent::Granted {
        return Err(refused());
    }
    let request = contract
        .keys
        .iter()
        .find(|k| k.name == params.name)
        .ok_or_else(refused)?;
    let key = request.bound.clone().ok_or_else(refused)?;
    if !contract.hosts.contains(&request.host) || !reach.contains(&request.host) {
        return Err(refused());
    }
    reply(&GuestKeyResult {
        app: contract.app.to_string(),
        host: request.host.clone(),
        key,
    })
}

/// What a change to a consent record does to the folder it is held for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// It gives hosts, a folder, or a key, which it holds for the folder
    /// at the app's Ref now.
    Gives,
    /// It gives a list, which holds the identity of its own folder: the
    /// record's stays as it is.
    Keeps,
}

/// Changes the consent record of the app at `target` with `change`, which
/// is given the app's contract as it stood, and answers that contract with
/// the API's contract as it stands after. A record left holding nothing is
/// removed. A change that refuses is refused before anything is written.
/// A change that gives makes the record the folder's now at the Ref, and
/// is refused for a folder the system gives no birth time for; any other
/// is never refused for the folder.
fn record(
    call: &Call<'_>,
    target: &Ref,
    kind: Change,
    change: impl Fn(&AppContract, &mut prefs::Consent) -> Result<()>,
) -> Result<(AppContract, Contract)> {
    let (root, _) = open_source(call, target)?;
    let folder = open_app(call, root, target, Op::Mount)?;
    let contract = app_contract(call, root, &folder, target)?;
    let holds = app_holds(call, root, &folder, target)?;
    let state = call
        .dispatcher
        .state
        .as_ref()
        .ok_or_else(|| RpcError::unsupported("this core keeps no machine state"))?;
    let held = match (kind, contract.identity) {
        (Change::Gives, None) => return Err(no_identity()),
        (Change::Gives, identity) => identity,
        (Change::Keeps, _) => None,
    };
    let app = contract.app.to_string();
    let mut scratch = prefs::Consent::empty(&app);
    change(&contract, &mut scratch)?;
    prefs::update(call.ctx, state, CONSENTS, |consents: &mut Consents| {
        consents.change(&app, |record| {
            if let Some(identity) = held {
                record.hold_for(identity);
            }
            // It passed above, on a record of its own.
            let _ = change(&contract, record);
            keep_holding(record, &folder, &contract);
        });
    })
    .map_err(|e| settings_error(call, e))?;
    let after = app_contract(call, root, &folder, target)?;
    let after = api_contract(call, &after, &holds);
    Ok((contract, after))
}

/// The refusal of a yes to an app whose folder the system gives no birth
/// time for: the core cannot tell it from a folder made later at its Ref.
fn no_identity() -> RpcError {
    RpcError::unsupported("the system gives no birth time for the app's folder")
}

/// `consent.grant`: records that the user accepts the exact host list the
/// app requests. The app's bound folders stay as they are.
pub(super) fn consent_grant(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentGrantParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let (_, contract) = record(call, &target, Change::Gives, |contract, record| {
        record.hosts.clone_from(&contract.hosts);
        Ok(())
    })?;
    reply(&ConsentGrantResult { contract })
}

/// `consent.revoke`: the app has no host again, whatever is at its Ref
/// (`take_back`).
pub(super) fn consent_revoke(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentRevokeParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    take_back(
        call,
        &target,
        |c| !c.hosts.is_empty(),
        |record| record.hosts.clear(),
    )?;
    let contract = contract_now(call, &target)?;
    reply(&ConsentRevokeResult { contract })
}

/// `consent.bind`: the user chose `folder` for the request `name` of the
/// app (`spec/capabilities.md` §5). The record keeps the folder as it
/// resolved, after in-root symlinks, since that is the Ref every read in
/// it is checked against, and `write`, the user's answer to a request that
/// asks to write there as well, which is for that folder alone. The app's
/// network consent stays as it is. A guest already open keeps no other
/// folder for that name, and writes in none once the yes to it is gone: it
/// holds what is new once it opens again.
pub(super) fn consent_bind(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentBindParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let chosen = call.parse_ref(&params.folder)?;
    let (root, _) = open_source(call, &chosen)?;
    let meta = root
        .stat(call.ctx, chosen.rel())
        .map_err(|e| fs_error(call, e, Some(&chosen), Op::Mount))?;
    if meta.kind != FsKind::Folder {
        return Err(RpcError::unsupported("not a folder"));
    }
    policy::check(call.capability, Op::Mount, &meta.resolved)
        .map_err(|_| call.refused(&chosen, Op::Mount))?;
    let bound = meta.resolved.to_string();
    let (before, contract) = record(call, &target, Change::Gives, |contract, record| {
        let Some(request) = contract.folders.iter().find(|f| f.name == params.name) else {
            return Err(RpcError::invalid_params(
                "/name",
                "not a folder the app's manifest asks for",
            ));
        };
        if params.write.is_some() && request.write.is_none() {
            return Err(RpcError::invalid_params(
                "/write",
                "the app's manifest does not ask to write there",
            ));
        }
        record.folders.retain(|b| b.name != params.name);
        record.folders.push(Binding {
            name: params.name.clone(),
            folder: bound.clone(),
            write: params.write,
        });
        record.folders.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    })?;
    let held = before.folders.iter().find(|f| f.name == params.name);
    let moved = held.is_some_and(|f| f.bound.as_ref().is_some_and(|was| *was != meta.resolved));
    if moved || params.write != Some(true) {
        let ends = if moved { OpSet::ALL } else { OpSet::CHANGES };
        call.dispatcher
            .unbind_guests(|app| *app == before.app, &Bound::Folder(params.name), ends);
    }
    reply(&ConsentBindResult { contract })
}

/// `consent.unbind`: the request `name` of the app has no folder again,
/// whatever is at the app's Ref (`take_back`), and at once for every guest
/// of the app that is open: taking a folder back loses none of a guest's
/// input, so it waits for nothing.
pub(super) fn consent_unbind(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentUnbindParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let name = params.name.as_str();
    let apps = take_back(
        call,
        &target,
        |c| c.folders.iter().any(|b| b.name == name),
        |record| record.folders.retain(|b| b.name != name),
    )?;
    call.dispatcher.unbind_guests(
        |app| apps.hold(app),
        &Bound::Folder(params.name),
        OpSet::ALL,
    );
    let contract = contract_now(call, &target)?;
    reply(&ConsentUnbindResult { contract })
}

/// `consent.bindDatabase`: the user chose the file `file` for the database
/// request `name` of the app (`spec/capabilities.md` §5), recorded as
/// `consent.bind` records a folder. A file that is no SQLite database, and
/// a request for a database of the app's own, are refused, and record
/// nothing.
pub(super) fn consent_bind_database(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentBindDatabaseParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let chosen = call.parse_ref(&params.file)?;
    let (root, _) = open_source(call, &chosen)?;
    let resolved = root
        .stat(call.ctx, chosen.rel())
        .map_err(|e| fs_error(call, e, Some(&chosen), Op::Mount))?
        .resolved;
    let most = SQLITE_HEADER.len() as u64;
    let may = allow(call, Op::Mount);
    let head = store::read_prefix(call.ctx, root, resolved.rel(), most, &may)
        .map_err(|e| store_error(call, e, &chosen, Op::Mount, None))?;
    if head != SQLITE_HEADER {
        return Err(RpcError::unsupported("not a SQLite database"));
    }
    let bound = resolved.to_string();
    let (before, contract) = record(call, &target, Change::Gives, |contract, record| {
        if !contract
            .databases
            .iter()
            .any(|d| d.name == params.name && !d.own)
        {
            return Err(RpcError::invalid_params(
                "/name",
                "not a database the app's manifest asks the user to choose",
            ));
        }
        record.databases.retain(|b| b.name != params.name);
        record.databases.push(DatabaseBinding {
            name: params.name.clone(),
            file: bound.clone(),
        });
        record.databases.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    })?;
    let held = before.databases.iter().find(|d| d.name == params.name);
    if held.is_some_and(|d| d.file.as_ref().is_some_and(|was| *was != resolved)) {
        call.dispatcher.unbind_guests(
            |app| *app == before.app,
            &Bound::Database(params.name),
            OpSet::ALL,
        );
    }
    reply(&ConsentBindDatabaseResult { contract })
}

/// `consent.unbindDatabase`: the request `name` of the app has no database
/// again, at once for every guest of the app that is open, as
/// `consent.unbind` takes a folder back.
pub(super) fn consent_unbind_database(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentUnbindDatabaseParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let name = params.name.as_str();
    let apps = take_back(
        call,
        &target,
        |c| c.databases.iter().any(|b| b.name == name),
        |record| record.databases.retain(|b| b.name != name),
    )?;
    call.dispatcher.unbind_guests(
        |app| apps.hold(app),
        &Bound::Database(params.name),
        OpSet::ALL,
    );
    let contract = contract_now(call, &target)?;
    reply(&ConsentUnbindDatabaseResult { contract })
}

/// `consent.catalog`: the user gives the app's page the list `name` its
/// manifest asks for, for the folder `main` is now, or takes it back
/// (`spec/capabilities.md` §5). A page's read checks the record each time
/// (`spec/bridge.md` §4), so a list taken back, or one given while `main`
/// was another folder, is not read by a guest already open.
pub(super) fn consent_catalog(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentCatalogParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    if !params.granted {
        let name = params.name.as_str();
        take_back(
            call,
            &target,
            |c| c.catalog.iter().any(|g| g.name == name),
            |record| record.catalog.retain(|g| g.name != name),
        )?;
        let contract = contract_now(call, &target)?;
        return reply(&ConsentCatalogResult { contract });
    }
    let at = given_at(call, &target);
    // A list keeps the identity of its own folder, and gives nothing
    // carried from another: giving one leaves what the record holds for
    // its hosts and folders as it is.
    let (_, contract) = record(call, &target, Change::Keeps, |contract, record| {
        record.catalog.retain(|g| g.name != params.name);
        let Some(list) = contract.catalog.iter().find(|l| l.name == params.name) else {
            return Err(RpcError::invalid_params(
                "/name",
                "not a list the app's manifest asks for",
            ));
        };
        // A page a link takes out of the app's folder, one in another
        // app's `data/`, or one in a folder another source is, is
        // written under another folder's grants: the user's yes to the
        // app is no yes to it. A folder
        // the core cannot tell from one made later at its Ref is given
        // none.
        let folder = match (contract.refused, contract.identity) {
            (Some(guest::Refused::Link), _) => {
                return Err(RpcError::refused(
                    Why::Link,
                    Some(&contract.entry),
                    Some(Op::Read),
                ));
            }
            (Some(guest::Refused::Data), _) => {
                return Err(RpcError::unsupported(
                    "the app's page lies in another app's data/",
                ));
            }
            (Some(guest::Refused::Source), _) => {
                return Err(RpcError::unsupported(
                    "the app's page lies in a folder another source is",
                ));
            }
            (Some(guest::Refused::Identity), _) | (None, None) => {
                return Err(RpcError::unsupported(
                    "the system gives no birth time for the app's folder",
                ));
            }
            (None, Some(folder)) => folder,
        };
        let Some(at) = at else {
            let main = SourceId::main();
            let missing = folder_of(call, &main).map_or(&main, |_| target.source());
            return Err(RpcError::unavailable_source(missing));
        };
        // Given at a Ref, the list replaces what the record held under
        // its name there, for whichever folder.
        record.catalog.push(prefs::Given {
            name: list.name.to_owned(),
            main: at.main.to_path_buf(),
            source: at.source.to_path_buf(),
            folder: Some(folder),
        });
        record.catalog.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    })?;
    reply(&ConsentCatalogResult {
        contract: Some(contract),
    })
}

/// The contract of the app at `target` for this caller, where one can be
/// read now, and none otherwise; a request stopped on the way says so.
fn contract_now(call: &Call<'_>, target: &Ref) -> Result<Option<Contract>> {
    let contract = open_source(call, target).and_then(|(root, _)| {
        let folder = open_app(call, root, target, Op::Mount)?;
        let contract = app_contract(call, root, &folder, target)?;
        let holds = app_holds(call, root, &folder, target)?;
        Ok(api_contract(call, &contract, &holds))
    });
    match contract {
        Ok(contract) => Ok(Some(contract)),
        Err(_) => {
            call.ctx.check().map_err(RpcError::stopped)?;
            Ok(None)
        }
    }
}

/// `consent.bindKey`: the user bound their key `key` to the key request
/// `name` of the app (`spec/capabilities.md` §5), at the host the
/// manifest names for it now. The core keeps the user's name for the key
/// and never the key, and cannot tell which keys the user holds: the
/// desktop shell offers those `artidir-keys` keeps for that host, and the
/// program refuses a key bound to another. Refused as a list is, for a
/// page someone else may write.
pub(super) fn consent_bind_key(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentBindKeyParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    if !artidir_base::grammar::is_name(&params.key) {
        return Err(RpcError::invalid_params("/key", "not a key's name"));
    }
    let (_, contract) = record(call, &target, Change::Gives, |contract, record| {
        let Some(request) = contract.keys.iter().find(|k| k.name == params.name) else {
            return Err(RpcError::invalid_params(
                "/name",
                "not a key the app's manifest asks for",
            ));
        };
        refuse_for_page(contract)?;
        record.keys.retain(|k| k.name != params.name);
        record.keys.push(prefs::KeyBinding {
            name: params.name.clone(),
            key: params.key.clone(),
            host: request.host.clone(),
        });
        record.keys.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    })?;
    reply(&ConsentBindKeyResult { contract })
}

/// `consent.unbindKey`: the key request `name` of the app has no key
/// again, whatever is at the app's Ref (`take_back`). A guest open sends
/// with it no more, since `guest.key` reads the record each time.
pub(super) fn consent_unbind_key(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: ConsentUnbindKeyParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let name = params.name.as_str();
    take_back(
        call,
        &target,
        |c| c.keys.iter().any(|k| k.name == name),
        |record| record.keys.retain(|k| k.name != name),
    )?;
    let contract = contract_now(call, &target)?;
    reply(&ConsentUnbindKeyResult { contract })
}

/// Refuses the user's yes to an app whose page is written under another
/// folder's grants, as `consent.catalog` refuses a list: a link takes it
/// out of the app's folder (`forbidden`, detail `link`), or it lies in
/// another app's `data/` or in a folder another source is
/// (`unsupported`).
fn refuse_for_page(contract: &AppContract) -> Result<()> {
    match contract.refused {
        Some(guest::Refused::Link) => Err(RpcError::refused(
            Why::Link,
            Some(&contract.entry),
            Some(Op::Read),
        )),
        Some(guest::Refused::Data) => Err(RpcError::unsupported(
            "the app's page lies in another app's data/",
        )),
        Some(guest::Refused::Source) => Err(RpcError::unsupported(
            "the app's page lies in a folder another source is",
        )),
        Some(guest::Refused::Identity) => Err(no_identity()),
        None => Ok(()),
    }
}

/// The apps a Ref names where something is taken back, folded.
struct Named(Vec<String>);

impl Named {
    fn hold(&self, app: &Ref) -> bool {
        self.0.contains(&fold(&app.to_string()))
    }
}

/// Takes back what `holds` finds in the records for `target`, with
/// `take`, writing the records only when one holds it, and answers the
/// apps `target` names, for their open guests. The user's no never needs
/// the contract: it holds whatever is at `target`, nothing, or an app
/// whose page, `data/`, or manifest cannot be read, among them. The reply
/// carries the contract where one can be read now (`contract_now`).
fn take_back(
    call: &Call<'_>,
    target: &Ref,
    holds: impl Fn(&prefs::Consent) -> bool,
    take: impl Fn(&mut prefs::Consent),
) -> Result<Named> {
    let state = call
        .dispatcher
        .state
        .as_ref()
        .ok_or_else(|| RpcError::unsupported("this core keeps no machine state"))?;
    // A record keyed by the Ref in any spelling a folder that does not
    // tell case apart would open is taken back, and so is one keyed by
    // the folder the Ref resolves to, where it opens now: a list is given
    // to the folder an app's Ref resolves to.
    let mut apps = vec![fold(&target.to_string())];
    if let Ok((root, _)) = open_source(call, target) {
        match root.open_dir(call.ctx, target.rel()) {
            Ok(dir) => apps.push(fold(&dir.resolved().to_string())),
            Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
            Err(_) => {}
        }
    }
    let held: Vec<String> = prefs::load::<Consents>(call.ctx, state, CONSENTS)
        .map_err(|e| settings_error(call, e))?
        .map(|(consents, _)| {
            consents
                .consents
                .into_iter()
                .filter(|c| apps.contains(&fold(&c.app)) && holds(c))
                .map(|c| c.app)
                .collect()
        })
        .unwrap_or_default();
    if held.is_empty() {
        return Ok(Named(apps));
    }
    prefs::update(call.ctx, state, CONSENTS, |consents: &mut Consents| {
        for app in &held {
            consents.change(app, &take);
        }
    })
    .map(|_| Named(apps))
    .map_err(|e| settings_error(call, e))
}

/// `app.entry`: the entry as a view in an MCP Apps host must receive it —
/// the client placed, no CSP — recorded in history as seen.
pub(super) fn app_entry(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: AppEntryParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let (root, path) = open_source(call, &target)?;
    let folder = open_app(call, root, &target, Op::Read)?;
    let entry = folder
        .resolved()
        .rel()
        .join_rel(
            &folder
                .entry
                .clone()
                .unwrap_or_else(|| folder.manifest().entry()),
        )
        .map_err(|_| RpcError::invalid_ref())?;
    let entry = Ref::new(folder.resolved().source().clone(), entry);
    let read = store::read(
        call.ctx,
        root,
        entry.rel(),
        limits::READ,
        &allow(call, Op::Read),
    )
    .map_err(|e| store_error(call, e, &entry, Op::Read, None))?;
    if let Some(history) = &call.dispatcher.history {
        history.seen(
            call.ctx,
            path,
            &read.resolved,
            &read.bytes,
            call.principal.kind,
        );
    }
    let text = String::from_utf8_lossy(&read.bytes);
    let mut injected = guest::client_script(Host::Mcp);
    if guest::uses_storage(&text) {
        let may = allow(call, Op::Read);
        let stored = guest::stored(call.ctx, root, folder.resolved(), &may, MCP_READ_MAX_BYTES)
            .map_err(|e| fs_error(call, e, Some(&target), Op::Read))?;
        injected.push_str(&guest::storage_script(&stored));
    }
    if let Some(database) = guest::database_script(&text) {
        injected.push_str(&database);
    }
    let html = guest::place(&text, &injected);
    reply(&AppEntryResult {
        html,
        r#ref: read.resolved.to_string(),
        revision: read.revision.to_string(),
    })
}

/// `core.contract`: what an author needs before writing an app.
pub(super) fn core_contract(_call: &Call<'_>) -> Result<Box<RawValue>> {
    reply(&CoreContractResult {
        api_version: API_VERSION,
        bridge_versions: BRIDGE_VERSIONS.to_vec(),
        format_versions: FORMAT_VERSIONS.to_vec(),
        guide: guest::GUIDE.to_owned(),
        icons: ICONS.iter().map(|i| (*i).to_owned()).collect(),
        limits: limits_by_name(),
        shapes: Some(ICON_SHAPES.iter().map(|s| s.name.to_owned()).collect()),
        templates: crate::templates::TEMPLATES
            .iter()
            .map(|t| t.name.to_owned())
            .collect(),
    })
}

/// Whether the caller's window shows a guest the folders and databases of
/// its app: the desktop's, and a device's, whose contract holds the ones it reads
/// (`app_contract`). A view in an MCP Apps host holds none.
fn shows_folders(call: &Call<'_>) -> bool {
    matches!(
        call.principal.kind,
        PrincipalKind::Shell | PrincipalKind::Device
    )
}

/// `app.state`: an app's InitialState (`spec/bridge.md` §2) — its data
/// files, at most `ListPageMax` and within a walk's bounds, each with its
/// revision and state and never its content. A save must pass both the app's contract (its manifest is
/// valid or absent; never its entry) and the caller's own grants, which a
/// named agent's grant to propose the write meets; a `.json` file whose
/// schema is unavailable is not writable.
pub(super) fn app_state(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: AppStateParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let at = match params.at.as_deref() {
        // The past is the shell's and a device's to read, as history is.
        Some(_) if call.principal.kind == PrincipalKind::Mcp => {
            return Err(RpcError::forbidden(None, None));
        }
        Some(text) => {
            let at = past::moment(call, text)?;
            past::history(call)?;
            Some(at)
        }
        None => None,
    };
    let (root, path) = open_source(call, &target)?;
    let folder = open_app(call, root, &target, Op::Read)?;
    let contract = app_contract(call, root, &folder, &target)?;
    if let Some(at) = at {
        return past_state(call, root, path, &target, &contract, at);
    }
    let own = guest::app_capability(call.principal.clone(), &contract);
    // A caller that may only propose the write may save too: its saves are
    // kept as proposals (`spec/refs-and-storage.md` §10).
    let may_write = |r: &Ref| {
        policy::check(&own, Op::Write, r).is_ok()
            && (policy::check(call.capability, Op::Write, r).is_ok()
                || super::propose::proposes(call, Op::Write, r))
    };
    // What the app may read, and the caller too: the desktop host builds a
    // guest's InitialState from this answer as the shell, so the caller's
    // grants alone would let a link in `data/` show the guest another
    // app's files. Each folder listed and each file read is checked where
    // it resolves (`spec/capabilities.md` §2).
    let may_read = |r: &Ref| {
        policy::check(&own, Op::Read, r).is_ok()
            && policy::check(call.capability, Op::Read, r).is_ok()
    };
    let app = contract.app.clone();
    let data = contract.data.clone();
    let writable = contract.writable && may_write(&data);
    // Its saves wait for the user: the page knows before its first save,
    // and removes nothing it means to keep.
    let proposes = writable && policy::check(call.capability, Op::Write, &data).is_err();
    let cap = as_usize::LIST_PAGE_MAX;
    let mut files = Vec::new();
    let mut truncated = false;
    // One for the whole answer: the app's manifest is read and each of its
    // schemas compiled once, however many files are judged.
    let mut memo = schema::Memo::default();
    let mut walk = root.walk(call.ctx, data.rel(), Bounds::scan(), &may_read);
    'walk: while let Some(reached) = walk.next() {
        let listing = match reached.listing {
            Ok(listing) => listing,
            Err(Unlisted::Failed(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
            // A `data/` that is there and cannot be read is not told as one
            // that holds nothing.
            Err(Unlisted::Failed(error))
                if reached.rel == *data.rel()
                    && !matches!(error, FsError::NotFound | FsError::NotAFolder) =>
            {
                return Err(fs_error(call, error, Some(&target), Op::Read));
            }
            Err(_) => continue,
        };
        // Each file is read in the folder the walk listed, still open.
        let folder = reached.folder.as_ref();
        for listed in listing.entries.iter().filter(|l| l.kind == EntryKind::File) {
            let Ok(rel) = reached.rel.join(&listed.name) else {
                continue;
            };
            if files.len() == cap {
                truncated = true;
                break 'walk;
            }
            let file = Ref::new(app.source().clone(), rel);
            if !may_read(&file) || contract.is_own_database(&file) {
                continue;
            }
            let save = may_write(&file);
            files.push(data_file(
                call, root, &app, folder, &file, save, &may_read, &mut memo,
            )?);
        }
    }
    truncated |= walk.truncated();
    // Only the desktop host binds folders and keys and gives lists, and a
    // device's window reads the folders and databases its contract holds: a
    // view in an
    // MCP Apps host is told that none of its requests is granted
    // (`spec/mcp.md` §4).
    let binds = call.principal.kind == PrincipalKind::Shell;
    let shows_folders = shows_folders(call);
    reply(&InitialState {
        app: app.to_string(),
        catalog: (!contract.catalog.is_empty()).then(|| {
            contract
                .catalog
                .iter()
                .map(|list| InitialStateCatalogItem {
                    granted: binds && list.granted,
                    name: list.name.to_owned(),
                })
                .collect()
        }),
        files,
        folders: (!contract.folders.is_empty()).then(|| {
            contract
                .folders
                .iter()
                .map(|state| InitialStateFolder {
                    granted: shows_folders && state.bound.is_some(),
                    name: state.name.clone(),
                    writable: (binds && state.write == Some(Writes::Granted)).then_some(true),
                })
                .collect()
        }),
        databases: (!contract.databases.is_empty()).then(|| {
            contract
                .databases
                .iter()
                .map(|state| InitialStateDatabase {
                    granted: shows_folders && state.file.is_some(),
                    name: state.name.clone(),
                })
                .collect()
        }),
        keys: (!contract.keys.is_empty()).then(|| {
            contract
                .keys
                .iter()
                .map(|key| InitialStateKey {
                    granted: binds && key.bound.is_some(),
                    name: key.name.clone(),
                })
                .collect()
        }),
        proposes: proposes.then_some(true),
        truncated,
        writable,
    })
}

/// `app.state` with `at`: the InitialState of a guest of the past
/// (decision 49). Its files are those of `data/` at `at`, each with its
/// revision and state then, judged against the app's schemas of now, and
/// its entry, where it lies there, as the page artidir had then; a file
/// whose bytes history no longer holds is `unreadable`. Nothing is
/// writable, nothing is proposed, and no list is given.
fn past_state(
    call: &Call<'_>,
    root: &Arc<Root>,
    path: &Path,
    target: &Ref,
    of_now: &AppContract,
    at: At,
) -> Result<Box<RawValue>> {
    past::reach(call, path, target, at)?;
    let contract = &of_now.for_past();
    let own = guest::past_capability(call.principal.clone(), contract);
    let may_read = |r: &Ref| {
        policy::check(&own, Op::Read, r).is_ok()
            && policy::check(call.capability, Op::Read, r).is_ok()
    };
    let app = contract.app.clone();
    let mut memo = schema::Memo::default();
    let listed = |_: &Rel, listing| match listing {
        Ok(listing) => Ok(Some(listing)),
        Err(Unlisted::Failed(FsError::Stopped(stop))) => Err(RpcError::stopped(stop)),
        Err(_) => Ok(None),
    };
    let walked = past::walk_disk(call, root, &contract.data, &may_read, &listed)?.at(
        call,
        root,
        path,
        at,
        &may_read,
        Some(&contract.entry),
    )?;
    let history = past::history(call)?;
    let cap = as_usize::LIST_PAGE_MAX;
    let mut truncated = walked.truncated;
    let mut chosen = Vec::new();
    for entry in &walked.entries {
        if entry.kind != EntryKind::File || of_now.is_own_database(&entry.target) {
            continue;
        }
        if chosen.len() == cap {
            truncated = true;
            break;
        }
        chosen.push(entry);
    }
    // Only the files the answer holds are judged, each the moment holds as
    // the disk does judged on the disk; history is then asked again of
    // them, so a write since the first look is read as after the moment
    // (`past`).
    let mut now = std::collections::HashMap::new();
    for entry in chosen.iter().filter(|e| e.was == Was::Now) {
        let state = data_state(call, root, None, &entry.target, &may_read, &mut memo)?;
        now.insert(entry.target.clone(), state);
    }
    let judged: Vec<Ref> = now.keys().cloned().collect();
    let again = past::files_since(call, root, path, &judged, at, Some(&contract.entry))?;
    let mut files = Vec::new();
    for entry in chosen {
        let was = match (&entry.was, &again) {
            (Was::Now, Some(again)) => again.was(history, call, path, &entry.target),
            (was, _) => was.clone(),
        };
        let (revision, state) = match &was {
            Was::Now => now
                .remove(&entry.target)
                .unwrap_or((None, DataState::Unreadable)),
            Was::Held(revision) => {
                held_state(call, root, history, &entry.target, revision, &mut memo)?
            }
            // Made since the first look: it was not there then.
            Was::Absent => continue,
            Was::Unknown => (None, DataState::Unreadable),
        };
        files.push(InitialStateFile {
            file: entry
                .target
                .rel()
                .below(app.rel())
                .map_or_else(|| entry.target.rel().to_string(), |b| b.to_string()),
            revision,
            state,
            writable: false,
        });
    }
    let shows_folders = shows_folders(call);
    reply(&InitialState {
        app: app.to_string(),
        catalog: (!contract.catalog.is_empty()).then(|| {
            contract
                .catalog
                .iter()
                .map(|list| InitialStateCatalogItem {
                    granted: false,
                    name: list.name.to_owned(),
                })
                .collect()
        }),
        files,
        folders: (!contract.folders.is_empty()).then(|| {
            contract
                .folders
                .iter()
                .map(|state| InitialStateFolder {
                    granted: shows_folders && state.bound.is_some(),
                    name: state.name.clone(),
                    writable: None,
                })
                .collect()
        }),
        databases: (!contract.databases.is_empty()).then(|| {
            contract
                .databases
                .iter()
                .map(|state| InitialStateDatabase {
                    granted: shows_folders && state.file.is_some(),
                    name: state.name.clone(),
                })
                .collect()
        }),
        keys: (!contract.keys.is_empty()).then(|| {
            contract
                .keys
                .iter()
                .map(|key| InitialStateKey {
                    granted: false,
                    name: key.name.clone(),
                })
                .collect()
        }),
        proposes: None,
        truncated,
        writable: false,
    })
}

/// The revision and state of `file` as it was at `revision`, from what
/// history kept of it: too large where the bytes were, judged as a data
/// file is where they are kept and fit a read, and `unreadable` where
/// history no longer holds them.
fn held_state(
    call: &Call<'_>,
    root: &Arc<Root>,
    history: &crate::history::History,
    file: &Ref,
    revision: &store::Revision,
    memo: &mut schema::Memo,
) -> Result<(Option<String>, DataState)> {
    let bytes = match history.kept_within(call.ctx, revision, limits::READ) {
        crate::history::KeptBytes::Bytes(bytes) => bytes,
        crate::history::KeptBytes::TooLarge(_) => {
            return Ok((Some(revision.to_string()), DataState::TooLarge));
        }
        crate::history::KeptBytes::Not => return Ok((None, DataState::Unreadable)),
    };
    if !file.rel().name().is_some_and(schema::is_json) {
        return Ok((Some(revision.to_string()), DataState::Valid));
    }
    let state = match schema::parse_json(&bytes) {
        Err(_) => DataState::InvalidJson,
        Ok(value) => {
            let conforms = memo
                .conforms(call.ctx, root, file, &value)
                .map_err(RpcError::stopped)?;
            if conforms {
                DataState::Valid
            } else {
                DataState::SchemaMismatch
            }
        }
    };
    Ok((Some(revision.to_string()), state))
}

/// One data file of InitialState, read in `folder` when the caller holds
/// its folder open; `may_write` is what the grants allow,
/// `allow` what may be read where the file resolves, and `memo` what the
/// answer has learned of its apps and their schemas. A request stopped
/// while the file is judged answers that it stopped.
#[expect(clippy::too_many_arguments)]
fn data_file(
    call: &Call<'_>,
    root: &Arc<Root>,
    app: &Ref,
    folder: Option<&OpenDir>,
    file: &Ref,
    may_write: bool,
    allow: Allow<'_>,
    memo: &mut schema::Memo,
) -> Result<InitialStateFile> {
    let name = file
        .rel()
        .below(app.rel())
        .map_or_else(|| file.rel().to_string(), |b| b.to_string());
    let may_save = may_write && memo.guard(call.ctx, root, file, None).is_ok();
    // The state is judged last: it answers a stop, so a save that a stop
    // refused is not told as the file's either.
    let (revision, state) = data_state(call, root, folder, file, allow, memo)?;
    Ok(InitialStateFile {
        file: name,
        revision,
        state,
        writable: may_save,
    })
}

/// A data file's revision and state (`spec/bridge.md` §2): a `.json` file
/// is read and checked against the schema its app maps to it; any other
/// file, and one too large to hold, only by its digest. Either is taken as
/// the dispatcher knows it of the same file unchanged, judged against the
/// same manifests and schemas (`spec/refs-and-storage.md` §4). A file that
/// resolves where `allow` refuses is `unreadable`. `memo` is what the
/// caller's answer has learned of the apps and their schemas. The file is
/// read in `folder` when the caller holds open the folder that the file's
/// parent reached (`store::read_in`).
///
/// A request stopped while the file is judged answers that it stopped
/// (`spec/limits.md`, `GuestRequestMaxSecs`): a file the stop kept from
/// being read is not `unreadable`, and one whose schema it kept from
/// being read is not `valid`.
pub(super) fn data_state(
    call: &Call<'_>,
    root: &Arc<Root>,
    folder: Option<&OpenDir>,
    file: &Ref,
    allow: Allow<'_>,
    memo: &mut schema::Memo,
) -> Result<(Option<String>, DataState)> {
    let json = file.rel().name().is_some_and(schema::is_json);
    let judged = if json {
        judged(call, root, folder, file, allow, memo)?
    } else {
        streamed(call, root, folder, file, allow)
    };
    // Once stopped, a context stays stopped: whichever step above the stop
    // refused, this check meets it.
    call.ctx.check().map_err(RpcError::stopped)?;
    Ok(judged)
}

/// A JSON data file's revision and state, as [`data_state`] gives them:
/// read and judged, or as the dispatcher knows them of the same file
/// unchanged on the same basis (`schema::Memo::basis`). Nothing a stop
/// kept from being judged is kept.
fn judged(
    call: &Call<'_>,
    root: &Arc<Root>,
    folder: Option<&OpenDir>,
    file: &Ref,
    allow: Allow<'_>,
    memo: &mut schema::Memo,
) -> Result<(Option<String>, DataState)> {
    let Ok(opened) = store::open_known(call.ctx, root, folder, file.rel(), allow) else {
        return Ok((None, DataState::Unreadable));
    };
    let basis = memo
        .basis(call.ctx, root, opened.resolved())
        .map_err(RpcError::stopped)?;
    let states = &call.dispatcher.states;
    if let Some(basis) = &basis
        && let Some((revision, state)) = opened.known(states, Some(basis))
    {
        return Ok((Some(revision.to_string()), state));
    }
    let (read, keep) = match opened.read(call.ctx, limits::READ) {
        Ok(read) => read,
        Err(StoreError::TooLarge { .. }) => return Ok(streamed(call, root, folder, file, allow)),
        Err(_) => return Ok((None, DataState::Unreadable)),
    };
    let state = match schema::parse_json(&read.bytes) {
        Err(_) => DataState::InvalidJson,
        Ok(value) => {
            let conforms = memo
                .conforms(call.ctx, root, &read.resolved, &value)
                .map_err(RpcError::stopped)?;
            if conforms {
                DataState::Valid
            } else {
                DataState::SchemaMismatch
            }
        }
    };
    if let Some(basis) = &basis {
        keep.keep(states, Some(basis), (read.revision.clone(), state));
    }
    Ok((Some(read.revision.to_string()), state))
}

/// A file's revision and state without holding its content.
fn streamed(
    call: &Call<'_>,
    root: &Root,
    folder: Option<&OpenDir>,
    file: &Ref,
    allow: Allow<'_>,
) -> (Option<String>, DataState) {
    let digests = &call.dispatcher.digests;
    match store::revision_of_known_in(call.ctx, root, folder, file.rel(), allow, digests) {
        Ok((revision, size)) if size > READ_MAX_BYTES => {
            (Some(revision.to_string()), DataState::TooLarge)
        }
        Ok((revision, _)) => (Some(revision.to_string()), DataState::Valid),
        Err(_) => (None, DataState::Unreadable),
    }
}
