//! `core/guest`: app contracts (`spec/capabilities.md` §4), network consent
//! and bound folders (§5), and what the core places ahead of a guest's own
//! bytes (`spec/rendering.md` §2): the policy, the client, for an entry
//! that uses web storage, the storage layer and its values (`storage`), and,
//! for one that names `download` or `database`, the layer of that name.
//!
//! An app's contract is three rules: it reads its own folder, and the
//! folder the user bound to each request of its manifest; it writes only
//! inside `data/`, and only while its manifest is valid or absent; and it
//! reaches nothing else: no network unless the user consented to the exact
//! host list its manifest requests. Manifest text never adds to that. A
//! standalone `.html` page reads itself and nothing else.

use crate::catalog::{self, Folder};
use crate::ctx::Ctx;
use crate::fsroot::{FsError, Root, rel_below};
use crate::limits::{
    BRIDGE_IN_FLIGHT_MAX, BRIDGE_MESSAGE_MAX_BYTES, DATA_MAX_FILES, DIAGNOSTIC_MESSAGE_MAX_BYTES,
    DIAGNOSTICS_RATE_MAX, REPORTER_CONNECT_MS,
};
use crate::manifest::{DATA, DATABASE_BESIDE, DATABASE_LOG, DatabaseAt, State, in_data};
use crate::policy::{Bound, Capability, Grant, Makes, Op, OpSet, Principal, folded_within};
use crate::prefs::{self, Consents};
use crate::refs::{Ref, Rel};
use crate::schema;
use crate::scope::{AGENT_INSTRUCTIONS, PROTECTED, Pattern, fold};
use std::sync::Arc;

mod storage;

pub(crate) use storage::{
    STORAGE, Stored, StoredFile, script as storage_script, stored, uses_storage,
};

/// The guest client, `@artidir/client` as the hosts inject it (decision 25): a
/// function expression the core calls with its configuration.
pub(crate) const CLIENT: &str = include_str!("../../kit/dist/artidir-client.js");

/// The download layer, `kit/src/download.js` as the desktop host injects it:
/// a function expression, called with nothing.
const DOWNLOAD: &str = include_str!("../../kit/dist/artidir-download.js");

/// The database layer, `kit/src/database.js` as both hosts inject it: a
/// function expression, called with nothing.
const DATABASE: &str = include_str!("../../kit/dist/artidir-database.js");

/// The authoring guide `core.contract` returns.
pub(crate) const GUIDE: &str = include_str!("guest/guide.md");

/// Which host renders the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    Desktop,
    Mcp,
}

impl Host {
    fn as_str(self) -> &'static str {
        match self {
            Host::Desktop => "desktop",
            Host::Mcp => "mcp",
        }
    }
}

/// The guest's content security policy (`spec/rendering.md` §2 item 1):
/// no network but the consented hosts, which the page connects to over
/// `https:` and `wss:` and shows images from over `https:`.
pub(crate) fn csp(hosts: &[String]) -> String {
    let connect = if hosts.is_empty() {
        "'none'".to_owned()
    } else {
        hosts
            .iter()
            .map(|h| format!("https://{h} wss://{h}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let images: String = hosts.iter().map(|h| format!(" https://{h}")).collect();
    format!(
        "default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval'; worker-src blob:; \
         style-src 'unsafe-inline'; img-src data: blob:{images}; font-src data:; \
         media-src data: blob:; connect-src {connect}; \
         frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'"
    )
}

/// The CSP as the `<meta>` element the desktop host's guests receive.
pub(crate) fn csp_meta(hosts: &[String]) -> String {
    format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{}\">",
        csp(hosts)
    )
}

/// The client as the classic `<script>` both hosts inject, with the host
/// kind and the limits it needs written into it.
pub(crate) fn client_script(host: Host) -> String {
    let mut config = serde_json::json!({
        "host": host.as_str(),
        "bridge": 2,
        "limits": {
            "BridgeMessageMaxBytes": BRIDGE_MESSAGE_MAX_BYTES,
            "DiagnosticMessageMaxBytes": DIAGNOSTIC_MESSAGE_MAX_BYTES,
            "DiagnosticsRateMax": DIAGNOSTICS_RATE_MAX,
            "ReporterConnectMs": REPORTER_CONNECT_MS,
        },
    });
    // Only the desktop host refuses requests past a budget.
    if host == Host::Desktop {
        config["limits"]["BridgeInFlightMax"] = BRIDGE_IN_FLIGHT_MAX.into();
    }
    // `<` never appears raw, so nothing in the configuration can close the
    // element.
    let config = config.to_string().replace('<', "\\u003c");
    format!("<script>{}({config});</script>", CLIENT.trim_end())
}

/// The download layer as a classic `<script>`, for an entry that names
/// `download`: a textual test, as the storage layer's is, so any mention
/// counts.
pub(crate) fn download_script(html: &str) -> Option<String> {
    html.contains("download")
        .then(|| format!("<script>{}();</script>", DOWNLOAD.trim_end()))
}

/// The database layer as a classic `<script>`, for an entry that names
/// `database`: a textual test, as the download layer's is.
pub(crate) fn database_script(html: &str) -> Option<String> {
    html.contains("database")
        .then(|| format!("<script>{}();</script>", DATABASE.trim_end()))
}

/// Places `injected` before any byte of `html` that can execute: directly
/// after a leading `<!doctype …>` — which a byte order mark and whitespace
/// may precede — and otherwise at the very beginning.
pub(crate) fn place(html: &str, injected: &str) -> String {
    let at = insertion_point(html);
    let mut out = String::with_capacity(html.len() + injected.len());
    out.push_str(html.get(..at).unwrap_or_default());
    out.push_str(injected);
    out.push_str(html.get(at..).unwrap_or(html));
    out
}

fn insertion_point(html: &str) -> usize {
    let start = html.len()
        - html
            .trim_start_matches('\u{feff}')
            .trim_start_matches([' ', '\t', '\n', '\r', '\u{c}'])
            .len();
    let rest = html.get(start..).unwrap_or_default();
    let doctype = rest
        .get(..9)
        .is_some_and(|head| head.eq_ignore_ascii_case("<!doctype"));
    if !doctype {
        return 0;
    }
    // The HTML tokenizer ends a doctype at its first `>`, even inside a
    // quoted identifier.
    rest.find('>').map_or(0, |end| start + end + 1)
}

/// Whether the user must consent before the app reaches the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Consent {
    NotNeeded,
    Required,
    Granted,
}

/// One mapped schema and whether it is available.
#[derive(Debug, Clone)]
pub(crate) struct SchemaState {
    pub(crate) pattern: String,
    pub(crate) schema: Ref,
    pub(crate) available: bool,
}

/// One folder request of the manifest and the folder the user bound to
/// it, if any (`spec/format.md` §3.3).
#[derive(Debug, Clone)]
pub(crate) struct FolderState {
    pub(crate) name: String,
    pub(crate) desc: Option<String>,
    /// The manifest's hint, as written: whether it names anything here is
    /// for the caller to find out.
    pub(crate) suggest: Option<Ref>,
    pub(crate) bound: Option<Ref>,
    /// For a request that asks to write there as well: the user's answer
    /// to that, for the folder bound now. None when it does not ask.
    pub(crate) write: Option<Writes>,
}

/// The user's answer to a request to write in a bound folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Writes {
    /// Not given yet, for the folder bound now.
    Required,
    Declined,
    Granted,
}

/// One database request of the manifest and the file that answers it, if
/// any (`spec/format.md` §3.11): the app's own, or the one the user bound.
#[derive(Debug, Clone)]
pub(crate) struct DatabaseState {
    pub(crate) name: String,
    pub(crate) desc: Option<String>,
    /// The manifest's hint, as written: whether it names anything here is
    /// for the caller to find out.
    pub(crate) suggest: Option<Ref>,
    /// Whether the manifest names a file of the app's own `data/`, which it
    /// reads with no question, as it reads the rest of its folder.
    pub(crate) own: bool,
    pub(crate) file: Option<Ref>,
}

/// One list of `catalog` the manifest asks for, and whether the user gave
/// it to the app's page (`spec/format.md` §3.6).
#[derive(Debug, Clone)]
pub(crate) struct ListState {
    pub(crate) name: &'static str,
    pub(crate) desc: Option<String>,
    pub(crate) granted: bool,
}

/// One key request of the manifest and the user's name for the key bound
/// to it, while that binding gives it (`spec/format.md` §3.9).
#[derive(Debug, Clone)]
pub(crate) struct KeyState {
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) desc: Option<String>,
    pub(crate) bound: Option<String>,
}

/// Why no list, and no key, can be given to an app now
/// (`spec/capabilities.md` §5), in the order a contract says them: the
/// first that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Refused {
    /// A link takes its entry out of its folder, or into its `data/`: its
    /// page is written under another folder's grants, or its data grants.
    Link,
    /// Its page lies in another app's `data/`, whose page writes it under
    /// its data grants.
    Data,
    /// Its page lies in a folder that another source is, below the app's
    /// folder: it is written under that source's grants, and nothing in
    /// that source knows it is an entry.
    Source,
    /// The system gives no birth time for its folder, so the core cannot
    /// tell it from another folder made later at its Ref.
    Identity,
}

/// An app's contract (`spec/api.md` §3, `spec/capabilities.md` §4).
#[derive(Debug, Clone)]
pub(crate) struct AppContract {
    /// The app folder, resolved.
    pub(crate) app: Ref,
    /// Its entry, relative to the folder.
    pub(crate) entry_rel: Rel,
    pub(crate) entry: Ref,
    /// Why no list, and no key, can be given to it now, judged for an app
    /// whose manifest asks for one; none when one can be.
    pub(crate) refused: Option<Refused>,
    /// Whether `refused` ends the lists and keys given to this folder: a refusal
    /// judged of where its page lies, never one counted for what could
    /// not be judged, nor [`Refused::Identity`], under which no list is
    /// given (`spec/capabilities.md` §5).
    pub(crate) ends: bool,
    /// Its page: its entry as it resolves, in its source. Judged for an
    /// app whose manifest asks for a list or a key, and none where a link takes the
    /// entry out of its code or it cannot be reached now.
    pub(crate) page: Option<Rel>,
    /// The identity of its folder, read from the folder opened: none where
    /// the system gives no birth time.
    pub(crate) identity: Option<prefs::Identity>,
    /// Whether it may write its `data/`: its manifest is valid or absent.
    pub(crate) writable: bool,
    pub(crate) data: Ref,
    /// The hosts its manifest requests.
    pub(crate) hosts: Vec<String>,
    pub(crate) consent: Consent,
    /// The folders its manifest asks for, in name order.
    pub(crate) folders: Vec<FolderState>,
    /// The databases its manifest asks for, in name order.
    pub(crate) databases: Vec<DatabaseState>,
    /// The lists its manifest asks its page may read.
    pub(crate) catalog: Vec<ListState>,
    /// The keys its manifest asks to use, in name order.
    pub(crate) keys: Vec<KeyState>,
}

impl AppContract {
    /// The contract as a device holds it, and a guest a device opens
    /// (decision 40): the network consent, the lists, and the keys the user
    /// gave the app in the Mac's window stay there, so every requested host
    /// needs consent again and neither request is given; a folder bound to
    /// the app, or a database it asks for, follows it where `reads`, the
    /// caller's own grants, reads that folder or file, and gives nothing the
    /// caller does not hold, and no writing there; its `data/`
    /// is writable only when `writes_data`, the same, says so.
    pub(crate) fn for_device(
        &self,
        writes_data: bool,
        reads: impl Fn(&Ref) -> bool,
    ) -> AppContract {
        let mut held = self.clone();
        if held.consent == Consent::Granted {
            held.consent = Consent::Required;
        }
        for folder in &mut held.folders {
            folder.bound = folder.bound.take().filter(&reads);
        }
        held.reads_folders_alone();
        for database in &mut held.databases {
            database.file = database.file.take().filter(&reads);
        }
        for list in &mut held.catalog {
            list.granted = false;
        }
        for key in &mut held.keys {
            key.bound = None;
        }
        held.writable &= writes_data;
        held
    }

    /// The contract as a guest of the past holds it (decision 49): the
    /// contract of now, which says what may be read, with nothing that
    /// reaches out: its `data/` is not writable, no host is consented, no
    /// list is given, no key is bound, and no database is read, since
    /// nothing keeps what one was. The folders bound now are read as they
    /// were, and not written in.
    pub(crate) fn for_past(&self) -> AppContract {
        let mut held = self.clone();
        held.reads_folders_alone();
        if held.consent == Consent::Granted {
            held.consent = Consent::Required;
        }
        for list in &mut held.catalog {
            list.granted = false;
        }
        for key in &mut held.keys {
            key.bound = None;
        }
        for database in &mut held.databases {
            database.file = None;
        }
        held.writable = false;
        held
    }

    /// Gives no list and no key, for `why` unless a reason said before it
    /// holds; the lists and keys given to the folder end where `judged`
    /// says it was judged of where the page lies.
    pub(crate) fn refuse(&mut self, why: Refused, judged: bool) {
        if self.refused.is_none_or(|said| why < said) {
            self.refused = Some(why);
            self.ends = judged;
        }
        for list in &mut self.catalog {
            list.granted = false;
        }
        for key in &mut self.keys {
            key.bound = None;
        }
    }

    /// Whether the page is judged for where it lies: its manifest asks for
    /// a list or a key, which a page someone else writes must not hold.
    pub(crate) fn judges_page(&self) -> bool {
        !self.catalog.is_empty() || !self.keys.is_empty()
    }

    /// Whether `file` is a database of the app's own, or a file SQLite
    /// keeps beside one, in any spelling: a program changes it in place, so
    /// it has no revision and is not told as a data file.
    pub(crate) fn is_own_database(&self, file: &Ref) -> bool {
        let named = fold(&file.to_string());
        self.databases
            .iter()
            .filter(|database| database.own)
            .filter_map(|database| database.file.as_ref())
            .any(|own| {
                named
                    .strip_prefix(fold(&own.to_string()).as_str())
                    .is_some_and(|rest| rest.is_empty() || DATABASE_BESIDE.contains(&rest))
            })
    }

    /// Leaves no folder the user let the app write in: each that asks is
    /// to be asked again.
    fn reads_folders_alone(&mut self) {
        for folder in &mut self.folders {
            folder.write = folder.write.map(|_| Writes::Required);
        }
    }

    /// The databases of the app's own and the files SQLite keeps beside
    /// each, as patterns of rels in its `data/`: a program fills them, and
    /// no page writes in one.
    fn own_database_files(&self) -> Vec<Pattern> {
        self.databases
            .iter()
            .filter(|database| database.own)
            .filter_map(|database| database.file.as_ref())
            .filter_map(|file| file.rel().as_str().strip_prefix(self.data.rel().as_str()))
            .filter_map(|below| below.strip_prefix('/'))
            .flat_map(|below| {
                std::iter::once("")
                    .chain(DATABASE_BESIDE)
                    .filter_map(move |beside| Pattern::literal(&format!("{below}{beside}")).ok())
            })
            .collect()
    }

    /// The hosts the guest may reach: the requested ones, once consented.
    pub(crate) fn consented_hosts(&self) -> &[String] {
        if self.consent == Consent::Granted {
            &self.hosts
        } else {
            &[]
        }
    }
}

/// What an app's folder holds, as its contract is shown with it: its data
/// counted and each of its schemas compiled. None of it grants anything,
/// so only what shows a contract asks for it.
#[derive(Debug, Clone)]
pub(crate) struct Holds {
    pub(crate) files: u64,
    pub(crate) truncated: bool,
    pub(crate) schemas: Vec<SchemaState>,
}

/// What the app `folder` in the source at `root` holds.
pub(crate) fn holds(ctx: &Ctx, root: &Arc<Root>, folder: &Folder) -> Result<Holds, FsError> {
    let app = folder.resolved();
    let data = app.join(DATA).map_err(|_| FsError::InvalidName)?;
    // What the app itself may read: a `data/` that links out of its folder
    // holds nothing of its own to count.
    let inside = |r: &Ref| r.source() == app.source() && r.rel().is_within(app.rel());
    let (files, truncated) = root.count_files(ctx, data.rel(), DATA_MAX_FILES, &inside)?;
    let manifest = folder.manifest();
    let available = schema::availability(ctx, root, app, manifest)?;
    let schemas = manifest
        .schemas
        .iter()
        .zip(available)
        .map(|(mapping, available)| {
            Ok(SchemaState {
                pattern: mapping.pattern.as_str().to_owned(),
                schema: app
                    .join_rel(&mapping.schema)
                    .map_err(|_| FsError::InvalidName)?,
                available,
            })
        })
        .collect::<Result<Vec<_>, FsError>>()?;
    Ok(Holds {
        files,
        truncated,
        schemas,
    })
}

/// Derives the contract of the app `folder` in the source at `root`, with
/// the consent records when machine state keeps them, and the folders
/// `main` and the app's source are now, which a list the user gave must
/// have been given for.
pub(crate) fn contract(
    ctx: &Ctx,
    root: &Arc<Root>,
    folder: &Folder,
    consents: Option<&Consents>,
    at: Option<prefs::GivenAt<'_>>,
) -> Result<AppContract, FsError> {
    let app = folder.resolved().clone();
    let entry_rel = folder
        .entry
        .clone()
        .unwrap_or_else(|| folder.manifest().entry());
    let within = |rel: &Rel| app.join_rel(rel).map_err(|_| FsError::InvalidName);
    let data = app.join(DATA).map_err(|_| FsError::InvalidName)?;
    let manifest = folder.manifest();
    // The user's consent and bindings give only to the folder they were
    // given to: another made at the app's Ref, and one the system gives no
    // birth time for, are given nothing (`spec/capabilities.md` §5).
    let identity = prefs::Identity::of(&folder.dir);
    let hosts = manifest.network.clone();
    let consent = if hosts.is_empty() {
        Consent::NotNeeded
    } else if consents.is_some_and(|c| c.granted(&app.to_string(), &hosts, identity)) {
        Consent::Granted
    } else {
        Consent::Required
    };
    // A binding is the user's record of a folder for a name the manifest
    // still asks for; one that is not a Ref binds nothing.
    let folders = manifest
        .folders
        .iter()
        .map(|request| {
            let binding = consents
                .and_then(|c| c.bound(&app.to_string(), &request.name, identity))
                .and_then(|b| Some((Ref::parse(&b.folder).ok()?, b.write)));
            let answer = binding.as_ref().and_then(|(_, write)| *write);
            FolderState {
                name: request.name.clone(),
                desc: request.desc.clone(),
                suggest: request.suggest.clone(),
                bound: binding.map(|(folder, _)| folder),
                write: request.write.then_some(match answer {
                    None => Writes::Required,
                    Some(false) => Writes::Declined,
                    Some(true) => Writes::Granted,
                }),
            }
        })
        .collect();
    // A database of the app's own is a file of its folder, which it reads
    // already; any other is the user's record of a file, as a folder's is.
    let databases = manifest
        .databases
        .iter()
        .map(|request| {
            let (own, suggest, file) = match &request.at {
                DatabaseAt::Own(file) => (true, None, data.join_rel(file).ok()),
                DatabaseAt::Chosen { suggest } => (
                    false,
                    suggest.clone(),
                    consents
                        .and_then(|c| c.database(&app.to_string(), &request.name, identity))
                        .and_then(|file| Ref::parse(file).ok()),
                ),
            };
            DatabaseState {
                name: request.name.clone(),
                desc: request.desc.clone(),
                suggest,
                own,
                file,
            }
        })
        .collect();
    // A list is given while the manifest asks for it, the user's record
    // holds it for the folders `main` and the app's source are now and for
    // this folder, and the app's page, where its entry resolves, lies in
    // its folder and in no other app's `data/`; a request alone gives
    // nothing. A key is given on the same judgment of where the page
    // lies. What cannot be judged of where the page lies refuses the
    // list and the key, and never keeps the contract from being read: only
    // a request stopped fails it.
    let (refused, ends, page) = if manifest.catalog.is_empty() && manifest.keys.is_empty() {
        (None, false, None)
    } else {
        match page_of(ctx, root, &app, &entry_rel)? {
            Page::Out => (Some(Refused::Link), true, None),
            Page::Unknown => (Some(Refused::Link), false, None),
            Page::At(page) => match across(in_others_data(ctx, root, app.rel(), &page))? {
                Across::There => (Some(Refused::Data), true, Some(page)),
                Across::Unknown => (Some(Refused::Data), false, Some(page)),
                Across::Clear => (
                    identity.is_none().then_some(Refused::Identity),
                    false,
                    Some(page),
                ),
            },
        }
    };
    let catalog = manifest
        .catalog
        .iter()
        .map(|request| ListState {
            name: request.name,
            desc: request.desc.clone(),
            granted: refused.is_none()
                && consents.is_some_and(|c| c.listed(&app.to_string(), request.name, at, identity)),
        })
        .collect();
    // A key is given while the user's binding holds it for this folder at
    // the host the manifest names for it now.
    let keys = manifest
        .keys
        .iter()
        .map(|request| KeyState {
            name: request.name.clone(),
            host: request.host.clone(),
            desc: request.desc.clone(),
            bound: consents
                .and_then(|c| c.key(&app.to_string(), &request.name, identity))
                .filter(|binding| refused.is_none() && binding.host == request.host)
                .map(|binding| binding.key.clone()),
        })
        .collect();
    Ok(AppContract {
        folders,
        databases,
        catalog,
        keys,
        entry: within(&entry_rel)?,
        entry_rel,
        refused,
        ends,
        page,
        identity,
        writable: manifest.state != State::Ignored,
        data,
        hosts,
        consent,
        app,
    })
}

/// Whether the page `page` of the app at `app`, both resolved in the
/// source at `root`, lies in another app's `data/` at any depth along it,
/// whose page writes it under its data grants: the app's folder is that
/// `data/` or lies in it, or its page lies in the `data/` of an app
/// inside it. Its own `data/` is no other's: its page never writes its
/// entry.
pub(crate) fn in_others_data(
    ctx: &Ctx,
    root: &Root,
    app: &Rel,
    page: &Rel,
) -> Result<bool, FsError> {
    Ok(catalog::data_owners_judged(ctx, root, page)?
        .iter()
        .any(|owner| owner.app != *app))
}

/// Where the page of an app lies, as [`page_of`] judges it.
enum Page {
    /// Its entry as it resolves, in the app's source, in its code.
    At(Rel),
    /// A link takes it out of the app's code.
    Out,
    /// Its entry cannot be reached now, for whatever reason.
    Unknown,
}

/// What a judgment found of where an app's page lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Across {
    /// It does not lie there.
    Clear,
    /// It lies there, judged.
    There,
    /// What could not be judged, which counts as lying there.
    Unknown,
}

/// What `judged` found: an error but a request stopped could not be
/// judged.
fn across(judged: Result<bool, FsError>) -> Result<Across, FsError> {
    match judged {
        Ok(true) => Ok(Across::There),
        Ok(false) => Ok(Across::Clear),
        Err(FsError::Stopped(stop)) => Err(stop.into()),
        Err(_) => Ok(Across::Unknown),
    }
}

/// Whether the page of the app `contract` describes, in the source at
/// `root`, lies in an app's `data/` in another of the sources `others`
/// whose folder holds this source's: [`in_others_data`], judged where
/// that source reaches the app. Where it does is found by the paths the
/// system gives for the folders the two sources hold open, and the folder
/// found there must be this source's own, by the device and inode it was
/// opened with. What cannot be judged counts as lying there: a path the
/// system does not give for this source's folder, that folder not read
/// now, or another folder found where the paths lead. Another source
/// whose folder the system no longer names holds no folder anyone
/// reaches. Only a request stopped fails.
pub(crate) fn in_data_around(
    ctx: &Ctx,
    root: &Root,
    contract: &AppContract,
    others: &[&Root],
) -> Result<Across, FsError> {
    let Some(page) = contract.page.as_ref().filter(|_| !others.is_empty()) else {
        return Ok(Across::Clear);
    };
    let Ok(here) = root.real_path() else {
        return Ok(Across::Unknown);
    };
    // The source's own folder that cannot be read now is not judged.
    match root.open_dir(ctx, &Rel::root()) {
        Err(FsError::Stopped(stop)) => return Err(stop.into()),
        Err(_) => return Ok(Across::Unknown),
        Ok(_) => {}
    }
    let mut found = Across::Clear;
    for other in others {
        let Ok(top) = other.real_path() else {
            continue;
        };
        let Some(above) = rel_below(&top, &here).filter(|rel| !rel.is_root()) else {
            continue;
        };
        let (Ok(app), Ok(page)) = (above.join_rel(contract.app.rel()), above.join_rel(page)) else {
            found = Across::Unknown;
            continue;
        };
        let judged = match other.open_dir(ctx, &above) {
            Ok(there) if there.identity() == root.identity() => {
                across(in_others_data(ctx, other, &app, &page))?
            }
            Ok(_) => Across::Unknown,
            Err(e) => across(Err(e))?,
        };
        match judged {
            Across::There => return Ok(Across::There),
            Across::Unknown => found = Across::Unknown,
            Across::Clear => {}
        }
    }
    Ok(found)
}

/// Whether the page of the app `contract` describes, in the source at
/// `root`, lies in a folder that another of the sources `others` is, at or
/// above the page's folder and below the app's: there it is written under
/// that source's grants, and nothing in that source knows it is an entry.
/// Each folder from the page's up to, not including, the app's is opened
/// and compared, by device and inode, with the folder each other source
/// holds open, as it was when that source opened, never by path: a folder
/// reached at two paths is one folder, and no other source's folder is
/// opened for it. A source at or above the app's folder reaches the app as
/// an app, whose walk reads its manifest. The page lies below the app's
/// folder in the spelling the system gives both ([`page_of`]). A bind
/// mount on Linux keeps the device and inode of the folder it mounts, so
/// a source mounted so is found, though no path and no `..` leads from
/// one to the other. A folder on the way that cannot be opened counts as
/// lying there; only a request stopped fails.
pub(crate) fn in_source_within(
    ctx: &Ctx,
    root: &Root,
    contract: &AppContract,
    others: &[&Root],
) -> Result<Across, FsError> {
    let Some(page) = contract.page.as_ref().filter(|_| !others.is_empty()) else {
        return Ok(Across::Clear);
    };
    let tops: Vec<(u64, u64)> = others.iter().map(|other| other.identity()).collect();
    let app = contract.app.rel();
    let mut found = Across::Clear;
    let mut folder = page.parent();
    while let Some(rel) = folder.filter(|rel| rel != app && rel.is_within(app)) {
        let judged = root
            .open_dir(ctx, &rel)
            .map(|dir| tops.contains(&dir.identity()));
        match across(judged)? {
            Across::There => return Ok(Across::There),
            Across::Unknown => found = Across::Unknown,
            Across::Clear => {}
        }
        folder = rel.parent();
    }
    Ok(found)
}

/// The page of the app at `app`, its folder resolved: its entry `entry`
/// where it resolves, in the app's source. `Out` where a link takes it out
/// of the app's code: out of its folder, or into its `data/`, which grants
/// other than its code's write. An entry the manifest names in `data/` is
/// guarded by that name. `Unknown` where it cannot be reached now, which
/// counts as out but is not judged. Only a request stopped fails.
fn page_of(ctx: &Ctx, root: &Root, app: &Ref, entry: &Rel) -> Result<Page, FsError> {
    let Ok(path) = app.rel().join_rel(entry) else {
        return Ok(Page::Out);
    };
    match root.stat(ctx, &path) {
        Ok(meta) => {
            let out = meta.resolved.source() != app.source()
                || meta.resolved.rel().below(app.rel()).is_none_or(|reached| {
                    in_data(&reached) && fold(reached.as_str()) != fold(entry.as_str())
                });
            Ok(if out {
                Page::Out
            } else {
                Page::At(meta.resolved.rel().clone())
            })
        }
        Err(FsError::Stopped(stop)) => Err(stop.into()),
        Err(_) => Ok(Page::Unknown),
    }
}

/// A guest instance's capability from its app's contract: read, list, and
/// watch its folder; write, create, and delete in its `data/` while it is
/// writable, never its entry nor a database of its own; open in its
/// source; read, list, and watch in each bound folder, and never open
/// there; write, create, and delete in each the user let it write in as
/// well; query and watch each database it has. Its hosts are the consented
/// ones.
pub(crate) fn app_capability(principal: Principal, contract: &AppContract) -> Capability {
    let app = &contract.app;
    let mut grants = vec![Grant::new(
        app.source().clone(),
        app.rel().clone(),
        OpSet::of(&[Op::Read, Op::List, Op::Watch]),
    )];
    if contract.writable {
        let mut grant = data_grant(&contract.data, &contract.entry_rel);
        grant.exclude.extend(contract.own_database_files());
        grants.push(grant);
    }
    grants.push(Grant::new(
        app.source().clone(),
        Rel::root(),
        OpSet::of(&[Op::Open]),
    ));
    grants.extend(
        contract
            .folders
            .iter()
            .filter_map(|state| Some(bound_grant(&state.name, state.bound.as_ref()?))),
    );
    grants.extend(
        contract
            .folders
            .iter()
            .filter(|state| state.write == Some(Writes::Granted))
            .filter_map(|state| bound_writes(&state.name, state.bound.as_ref()?, app)),
    );
    grants.extend(
        contract
            .databases
            .iter()
            .filter_map(|state| {
                let name = state.name.clone();
                let bound = if state.own {
                    Bound::OwnDatabase(name)
                } else {
                    Bound::Database(name)
                };
                Some(database_grants(&bound, state.file.as_ref()?))
            })
            .flatten(),
    );
    Capability {
        principal,
        grants,
        hosts: contract.consented_hosts().to_vec(),
        agent: None,
    }
}

/// The capability of a guest of the past (decision 49): read and list in
/// the app's folder and in each folder bound to it, as they were at its
/// moment. It writes nothing, opens nothing, watches nothing, and reaches
/// no host.
pub(crate) fn past_capability(principal: Principal, contract: &AppContract) -> Capability {
    let app = &contract.app;
    let reads = OpSet::of(&[Op::Read, Op::List]);
    let mut grants = vec![Grant::new(app.source().clone(), app.rel().clone(), reads)];
    grants.extend(contract.folders.iter().filter_map(|state| {
        let folder = state.bound.as_ref()?;
        Some(
            Grant::new(folder.source().clone(), folder.rel().clone(), reads)
                .bound(Bound::Folder(state.name.clone())),
        )
    }));
    Capability {
        principal,
        grants,
        hosts: Vec::new(),
        agent: None,
    }
}

/// What the folder bound to the request `name` gives: read, list, and
/// watch in it and below it. It holds no `open`: the app form of
/// `arti_open` names a Ref, and a guest that guessed one in its folder
/// would learn where the folder is. The folder form opens a file the
/// binding reads, checking `read` (`spec/bridge.md` §4).
fn bound_grant(name: &str, folder: &Ref) -> Grant {
    Grant::new(
        folder.source().clone(),
        folder.rel().clone(),
        OpSet::of(&[Op::Read, Op::List, Op::Watch]),
    )
    .bound(Bound::Folder(name.to_owned()))
}

/// What the user's yes to writing gives the app at `app` in the folder
/// bound to its request `name` (`spec/capabilities.md` §4): write, create,
/// and delete of files there, each judged at the write by the walk of the
/// folders above it, and never a name an app or an agent runs by. The
/// app's own folder is left to its data grant: none where the folder lies
/// in it, or where its name cannot be left out.
fn bound_writes(name: &str, folder: &Ref, app: &Ref) -> Option<Grant> {
    let mut exclude = kept_names()?;
    if app.source() == folder.source() {
        if folded_within(folder, app) {
            return None;
        }
        if folded_within(app, folder) {
            let below: Vec<&str> = app
                .rel()
                .segments()
                .skip(folder.rel().segments().count())
                .collect();
            exclude.push(Pattern::literal_and_below(&below.join("/")).ok()?);
        }
    }
    Some(
        Grant::new(
            folder.source().clone(),
            folder.rel().clone(),
            OpSet::CHANGES,
        )
        .exclude(exclude)
        .makes(Makes::Files)
        .outside_code()
        .bound(Bound::Folder(name.to_owned())),
    )
}

/// The names no write through a binding takes, at any depth and in any
/// spelling: an app's page and manifest, and the instructions coding
/// agents read by name.
fn kept_names() -> Option<Vec<Pattern>> {
    PROTECTED
        .iter()
        .chain(&AGENT_INSTRUCTIONS)
        .map(|name| Pattern::parse(&format!("**/{name}")).ok())
        .collect()
}

/// What the database `file` of the request `bound` gives: a statement that
/// reads it, and to hear when it, or the log beside it, changes. It is no
/// read of the file's bytes, of its folder, or of a file beside it.
fn database_grants(bound: &Bound, file: &Ref) -> Vec<Grant> {
    let grant = |rel: Rel, ops: &[Op]| {
        Grant::new(file.source().clone(), rel, OpSet::of(ops)).bound(bound.clone())
    };
    let log = Rel::parse(&format!("{}{DATABASE_LOG}", file.rel())).ok();
    std::iter::once(grant(file.rel().clone(), &[Op::Query, Op::Watch]))
        .chain(log.map(|rel| grant(rel, &[Op::Watch])))
        .collect()
}

/// Write, create, and delete in an app's `data/`, never its entry (a
/// protected name, matched in every spelling), nor a file a folder above
/// the app names as its entry, judged at the write.
pub(crate) fn data_grant(data: &Ref, entry_rel: &Rel) -> Grant {
    let mut exclude = Vec::new();
    if in_data(entry_rel) {
        let below: Vec<&str> = entry_rel.segments().skip(1).collect();
        if let Ok(pattern) = Pattern::literal(&below.join("/")) {
            exclude.push(pattern);
        }
    }
    Grant::new(
        data.source().clone(),
        data.rel().clone(),
        OpSet::of(&[Op::Write, Op::Create, Op::Delete]),
    )
    .exclude(exclude)
    .makes(Makes::Any)
    .for_app(&data.rel().parent().unwrap_or_else(Rel::root))
}

/// A standalone page's capability: read itself, nothing else.
pub(crate) fn page_capability(principal: Principal, page: &Ref) -> Capability {
    Capability {
        principal,
        grants: vec![
            Grant::new(
                page.source().clone(),
                page.rel().clone(),
                OpSet::of(&[Op::Read]),
            )
            .files(vec![page.rel().clone()]),
        ],
        hosts: Vec::new(),
        agent: None,
    }
}

#[cfg(test)]
mod tests;
