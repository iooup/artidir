//! The dispatcher: the one way hosts reach the core (`spec/api.md` §1).
//!
//! A call goes through fixed steps, and a request stops at the first that
//! refuses it: parse the JSON-RPC 2.0 object (params stay raw JSON text),
//! find the method, check the principal's kind against the method table,
//! validate the params against the schema, parse every Ref the params name,
//! check the principal's capability for the method's op on each of them,
//! then run the handler. Everything after parsing runs under
//! `catch_unwind`: a panic becomes `internal` with a correlation id, logged
//! here and never sent. The dispatcher is synchronous and safe to share
//! between threads. The source table is in `sources`.

mod sources;

#[cfg(test)]
pub(crate) use sources::held;
use sources::{Lies, Machine};
pub(crate) use sources::{
    Overlap, Placed, SOURCES, Source, Sources, SourcesError, SourcesFile, open_sources,
    source_id_from,
};

use super::api::{DataState, METHODS, MethodOp, MethodSpec};
use super::devices::{HeldDevice, Stamp};
use super::error::{RpcError, Why};
use super::handlers::HANDLERS;
use super::notices::{Notification, Queues};
use super::validate::{Invalid, Schema};
use crate::clock::{Clock, SystemClock, unix_ms};
use crate::ctx::Ctx;
use crate::diag::Diagnostics;
use crate::fsroot::Root;
use crate::held::{Holder, Slot};
use crate::history::{self, At, History};
use crate::limits::DIAGNOSTICS_RATE_MAX;
use crate::policy::{self, Bound, Capability, Grant, Op, OpSet, Principal, PrincipalKind};
use crate::proposals::{self, Proposals};
use crate::refs::{OwnRoot, Ref, SourceId};
use crate::schema;
use crate::search::Index;
use crate::store::{Digests, Known, Revision, random_u64};
use crate::watch::{Touch, Watch};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

/// Where a dispatcher finds its sources and its machine state.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub sources: Vec<SourceConfig>,
    /// The machine-state folder (`spec/refs-and-storage.md` §6); none keeps
    /// no history.
    pub state: Option<PathBuf>,
    /// When set, the sources come from machine state instead of `sources`:
    /// the workspace folder `sources.json` names (this one when it names
    /// none) as `main`, and its mounted sources, checked again before each
    /// request (`spec/refs-and-storage.md` §1). Needs `state`.
    pub workspace: Option<PathBuf>,
}

/// A source: its id and its root's native path, which stays in the core.
#[derive(Debug, Clone)]
pub struct SourceConfig {
    pub id: String,
    pub root: PathBuf,
}

/// Why a dispatcher could not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// A source id outside `^[a-z0-9][a-z0-9-]{0,31}$`.
    SourceId(String),
    /// Two sources with one id.
    DuplicateSource(String),
    /// The machine-state folder cannot be opened or created.
    State,
    /// The folder of the first source is, is inside, or is around the
    /// folder of the second, an earlier one: one file would have two
    /// Refs (`spec/refs-and-storage.md` §1).
    Overlap(String, String),
    /// The folder of the source is, is inside, or is around artidir's
    /// machine state, whose files hold every grant and consent.
    MachineState(String),
    /// The default workspace folder the host gave, which `sources.json`
    /// does not replace, is, is inside, or is around machine state.
    Workspace,
    /// Where the folder of the source lies against machine state or an
    /// earlier source cannot be told.
    OverlapUnknown(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::SourceId(id) => write!(f, "not a source id: {id:?}"),
            ConfigError::DuplicateSource(id) => write!(f, "two sources are named {id:?}"),
            ConfigError::State => f.write_str("the machine-state folder cannot be opened"),
            ConfigError::Overlap(later, earlier) => write!(
                f,
                "the folder of source {later:?} is, is inside, or is around the folder of source {earlier:?}: give sources whose folders do not overlap"
            ),
            ConfigError::MachineState(id) => write!(
                f,
                "the folder of source {id:?} is, is inside, or is around artidir's machine state: give a source apart from it"
            ),
            ConfigError::Workspace => write!(
                f,
                "the workspace folder is, is inside, or is around artidir's machine state: choose the two folders apart"
            ),
            ConfigError::OverlapUnknown(id) => write!(
                f,
                "where the folder of source {id:?} lies against artidir's machine state or another source cannot be told: give a folder whose folders above can be searched"
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

impl ConfigError {
    /// The next step where machine state cannot be opened, a fixed English
    /// sentence (`spec/cli.md` §2.2): the one `artidir doctor` gives with
    /// the issue that says a start would stop so (§2.1). None for the
    /// others, whose step a host words itself.
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            ConfigError::State => Some(crate::prefs::STATE_HINT),
            ConfigError::SourceId(_)
            | ConfigError::DuplicateSource(_)
            | ConfigError::Overlap(..)
            | ConfigError::MachineState(_)
            | ConfigError::Workspace
            | ConfigError::OverlapUnknown(_) => None,
        }
    }
}

/// The reply to one request: the text of a JSON-RPC 2.0 response, or none
/// for a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    text: Option<String>,
}

impl Response {
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// A result on one line (`spec/api.md` §1), a JSON value keeping its
    /// exact text.
    fn result(id: &str, result: &RawValue) -> Response {
        Response::line(format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{}}}",
            result.get()
        ))
    }

    /// An error on one line, as a result: its `data` may carry a JSON
    /// value's exact text (a conflict's current content).
    fn error(id: &str, error: &RpcError) -> Response {
        Response::line(format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{}}}",
            error.to_text()
        ))
    }

    /// `text` on one line: a raw line break in valid JSON text is
    /// whitespace — inside a string it is escaped — so each becomes a
    /// space, and a JSON value keeps its exact text otherwise.
    fn line(text: String) -> Response {
        let text = if text.contains(['\n', '\r']) {
            text.replace(['\n', '\r'], " ")
        } else {
            text
        };
        Response { text: Some(text) }
    }
}

/// `raw` on one line, as [`Response::line`] writes a reply.
fn one_line(raw: Box<RawValue>) -> Box<RawValue> {
    if !raw.get().contains(['\n', '\r']) {
        return raw;
    }
    RawValue::from_string(raw.get().replace(['\n', '\r'], " ")).unwrap_or(raw)
}

/// A handler: typed params in, a JSON result out.
pub(crate) type Handler = fn(&Call<'_>) -> Result<Box<RawValue>, RpcError>;

/// Every Ref the params name, parsed against the sources.
fn named_refs(
    sources: &[Source],
    schema: &Schema,
    method: &str,
    params: &Value,
) -> Result<Vec<Ref>, RpcError> {
    let mut refs = Vec::new();
    for (name, list) in schema.ref_params(method) {
        let texts: Vec<&str> = match params.get(&name) {
            None => continue,
            Some(Value::Array(items)) if list => items.iter().filter_map(Value::as_str).collect(),
            Some(value) => value.as_str().into_iter().collect(),
        };
        for text in texts {
            refs.push(parse_ref(sources, text)?);
        }
    }
    Ok(refs)
}

/// A Ref in one of `sources`.
fn parse_ref(sources: &[Source], text: &str) -> Result<Ref, RpcError> {
    Ref::parse_known(text, |id| sources.iter().any(|s| &s.id == id))
        .map_err(|_| RpcError::invalid_ref())
}

/// What a handler receives.
#[derive(Clone, Copy)]
pub(crate) struct Call<'a> {
    pub(crate) ctx: &'a Ctx,
    pub(crate) principal: &'a Principal,
    pub(crate) capability: &'a Capability,
    /// The params exactly as the request carried them.
    pub(crate) params: &'a RawValue,
    pub(crate) method: &'a MethodSpec,
    pub(crate) dispatcher: &'a Dispatcher,
    /// The sources this request sees.
    pub(crate) sources: &'a [Source],
}

impl Call<'_> {
    /// A Ref in one of the sources this request sees.
    pub(crate) fn parse_ref(&self, text: &str) -> Result<Ref, RpcError> {
        parse_ref(self.sources, text)
    }

    pub(crate) fn source(&self, id: &SourceId) -> Option<&Source> {
        self.sources.iter().find(|s| &s.id == id)
    }

    /// The params as their generated type. They passed the schema, so a
    /// failure here is the generator's bug.
    pub(crate) fn params<T: DeserializeOwned>(&self) -> Result<T, RpcError> {
        serde_json::from_str(self.params.get()).map_err(|e| {
            self.internal(&format!(
                "params of {} passed the schema but not their type: {e}",
                self.method.name
            ))
        })
    }

    /// Logs `detail` under a fresh correlation id and returns `internal`.
    pub(crate) fn internal(&self, detail: &str) -> RpcError {
        self.dispatcher.internal(detail)
    }

    /// The fingerprint of the key the device listener proves this machine
    /// with, for a device to be given beside its secret; none where the
    /// host runs no listener. A key that cannot be read is `internal`: a
    /// link without one would have the device trust anything that answers.
    pub(crate) fn listener_key(&self) -> Result<Option<String>, RpcError> {
        let key = self.dispatcher.listener_key.as_ref();
        key.map(|key| key().map_err(|why| self.internal(&why)))
            .transpose()
    }

    /// `forbidden` for `op` on `target`, where this caller's grants fall
    /// short: saying whether an app keeps the file read-only (`refused`).
    pub(crate) fn refused(&self, target: &Ref, op: Op) -> RpcError {
        refused(self.ctx, self.sources, self.capability, target, op)
    }
}

/// `forbidden` for `op` on `target` where `capability` falls short:
/// `read_only` when the op changes files and an app keeps `target`
/// read-only, whatever the grants, otherwise `not_granted`. Only a caller
/// that may read `target` learns what its app does, so a refusal reveals
/// nothing the caller could not read. A request stopped while the app is
/// read is answered that it stopped (`spec/limits.md`,
/// `GuestRequestMaxSecs`): it is refused all the same, and not told a
/// reason it did not read.
pub(crate) fn refused(
    ctx: &Ctx,
    sources: &[Source],
    capability: &Capability,
    target: &Ref,
    op: Op,
) -> RpcError {
    let changes = matches!(op, Op::Write | Op::Create | Op::Delete);
    let reads = policy::check(capability, Op::Read, target).is_ok();
    let root = sources
        .iter()
        .find(|s| &s.id == target.source())
        .and_then(|s| s.root.as_ref());
    let why = match root {
        Some(root) if changes && reads => match schema::read_only(ctx, root, target) {
            Ok(true) => Why::ReadOnly,
            Ok(false) => Why::NotGranted,
            Err(stop) => return RpcError::stopped(stop),
        },
        _ => Why::NotGranted,
    };
    RpcError::refused(why, Some(target), Some(op))
}

/// A handler's result as JSON.
pub(crate) fn reply<T: Serialize>(value: &T) -> Result<Box<RawValue>, RpcError> {
    serde_json::value::to_raw_value(value)
        .map_err(|e| RpcError::bug(&format!("a result does not serialize: {e}")))
}

type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// How a host asks the system to show a path: selected in the file
/// manager, or opened in the application a bundle identifier names
/// (`artifact.reveal`). The path never leaves the host's process.
pub(crate) type Reveal = Arc<dyn Fn(&Path, Option<&str>) -> std::io::Result<()> + Send + Sync>;

/// How a host runs one statement on a database: the request of
/// `query/README.md` in, its answer out, how long it may take before the
/// host ends it (`arti_query`), and whether the request it is for goes on.
/// The path in it never leaves the host's processes.
pub(crate) type Query =
    Arc<dyn Fn(&[u8], Duration, &dyn Fn() -> bool) -> std::io::Result<Vec<u8>> + Send + Sync>;

/// How a host reads the fingerprint of the key its device listener proves
/// this machine with, or why it cannot.
type ListenerKey = Arc<dyn Fn() -> Result<String, String> + Send + Sync>;

/// An open guest instance: its app folder or page, the folder its page
/// came from as its contract read it (none for a page, and for a folder
/// the core cannot tell from another), the principal that opened it — the
/// shell, or a device — and, for a guest of the past, its moment.
struct OpenGuest {
    app: Ref,
    folder: Option<crate::prefs::Identity>,
    opener: Principal,
    past: Option<Past>,
    /// For a guest a device opened: `consents.json` as it was when the
    /// guest's folders were last judged against it; none until they are.
    judged: Option<Option<Stamp>>,
}

/// What a guest of the past reads: its moment, and the file its page
/// opened with, which each of its reads takes as the entry, as
/// `guest.open` did (`history::Since::was`).
pub(crate) struct Past {
    pub(crate) at: At,
    pub(crate) entry: Ref,
}

/// What a guest of the past may call (`spec/refs-and-storage.md` §8):
/// its tools, whose reads
/// read the past and whose other tools it is refused, and what tells it of
/// the core and lets a watch go. Everything else a guest may call writes,
/// watches, records, or reads the present, and is refused with
/// `forbidden`, `detail: "past"`.
const PAST_METHODS: [&str; 4] = [
    "core.contract",
    "core.hello",
    "tool.call",
    "watch.unsubscribe",
];

/// The tools a guest of the past may call: those that read, which read
/// the past (`spec/refs-and-storage.md` §8).
/// Every other tool writes, opens, reports, or
/// reaches past the app, and is refused with `forbidden`, `detail: "past"`,
/// before its arguments are judged.
pub(crate) const PAST_TOOLS: [&str; 3] = ["arti_read", "arti_read_many", "arti_list"];

/// Whether a guest of the past may call `method` with `params`: a method
/// of `PAST_METHODS`, and for `tool.call` a tool of `PAST_TOOLS`. A
/// `tool.call` whose name cannot be read here is left to its schema.
fn past_may(method: &str, params: Option<&RawValue>) -> bool {
    #[derive(serde::Deserialize)]
    struct Named<'a> {
        #[serde(borrow)]
        name: Option<std::borrow::Cow<'a, str>>,
    }
    if !PAST_METHODS.contains(&method) {
        return false;
    }
    if method != "tool.call" {
        return true;
    }
    let name = params
        .and_then(|params| serde_json::from_str::<Named<'_>>(params.get()).ok())
        .and_then(|named| named.name);
    name.is_none_or(|name| PAST_TOOLS.contains(&name.as_ref()))
}

/// The core's entry point for every host.
pub struct Dispatcher {
    sources: Arc<RwLock<Sources>>,
    machine: Option<Machine>,
    pub(crate) history: Option<Arc<History>>,
    /// The search index, a disposable projection of the sources.
    pub(crate) index: Arc<Index>,
    /// The digests of files that stayed as they were (`catalog.agents`,
    /// `app.state`).
    pub(crate) digests: Digests,
    /// The revision and state of JSON data files that stayed as they were,
    /// judged against manifests and schemas that did too (`app.state`,
    /// `catalog.agents`).
    pub(crate) states: Known<(Revision, DataState)>,
    /// Subscriptions, and the source streams that drop search snapshots.
    pub(crate) watch: Watch,
    /// What holds the workspace's apps' own files as the watch tells of
    /// changes; none until the host asks for it (`with_holding`).
    held: Slot,
    /// The notification queue of each principal that asked for one.
    notices: Arc<Queues>,
    /// The machine-state folder, for settings files; none keeps none.
    pub(crate) state: Option<Arc<Root>>,
    /// Where the machine-state folder lies, read once at start: no source
    /// is, lies inside, or holds it (`spec/refs-and-storage.md` §1).
    pub(crate) state_placed: Option<Arc<Placed>>,
    /// What guests and views report; none without machine state.
    pub(crate) diagnostics: Option<Diagnostics>,
    /// What named agents propose; none without machine state.
    pub(crate) proposals: Option<Proposals>,
    /// Diagnostics accepted this minute, per guest instance or per app.
    rates: Mutex<HashMap<String, (u64, u64)>>,
    clock: Arc<dyn Clock>,
    /// Open guest instances: each one's app folder, or its page, and who
    /// opened it.
    guests: RwLock<HashMap<String, OpenGuest>>,
    /// What each device whose capability was minted holds, by its id, as
    /// `core.hello` tells it (`spec/api.md` §2).
    pub(crate) devices: RwLock<HashMap<String, HeldDevice>>,
    handlers: BTreeMap<&'static str, Handler>,
    /// Capabilities minted for principals other than the shell.
    minted: RwLock<HashMap<Principal, Capability>>,
    log: Log,
    /// How to show a path outside artidir; none answers `unsupported`.
    pub(crate) reveal: Option<Reveal>,
    /// How to run a statement on a database; none answers `unsupported`.
    pub(crate) query: Option<Query>,
    /// What names the key the device listener proves this machine with;
    /// none where the host runs none.
    pub(crate) listener_key: Option<ListenerKey>,
    /// Whether a read of the one file a person opened has the system bring
    /// it when it is not on this machine.
    pub(crate) downloads: bool,
}

/// The methods a named agent that holds `propose` where it may not write
/// calls to propose (`spec/refs-and-storage.md` §10): the dispatcher lets them through on
/// `propose`, and their handlers keep a proposal in place of the write.
/// Every other method that changes a file asks for its own op alone.
const PROPOSING: [&str; 3] = ["file.create", "file.delete", "file.write"];

impl Dispatcher {
    /// Opens every source (one whose root cannot be opened stays listed,
    /// unavailable) and the history in the machine-state folder.
    pub fn new(config: Config) -> Result<Dispatcher, ConfigError> {
        Dispatcher::with_clock(config, Arc::new(SystemClock))
    }

    pub(crate) fn with_clock(
        config: Config,
        clock: Arc<dyn Clock>,
    ) -> Result<Dispatcher, ConfigError> {
        let ctx = Ctx::background();
        let (history, state, diagnostics, proposals) = match config.state {
            Some(state) => {
                // Judged as `artidir doctor` judges it, so a folder doctor
                // says cannot be opened stops the start, and only such.
                if matches!(
                    crate::prefs::state_folder(&ctx, &state),
                    crate::prefs::StateFolder::Unopened
                ) {
                    return Err(ConfigError::State);
                }
                let history = History::open(&ctx, &state.join(history::FOLDER), Arc::clone(&clock))
                    .map_err(|_| ConfigError::State)?;
                let root = Root::open(&ctx, SourceId::own(OwnRoot::State), &state)
                    .map_err(|_| ConfigError::State)?;
                let diagnostics = Diagnostics::open(&ctx, &state.join("diagnostics"))
                    .map_err(|_| ConfigError::State)?;
                let proposals = Proposals::open(&ctx, &state.join(proposals::FOLDER))
                    .map_err(|_| ConfigError::State)?;
                (
                    Some(Arc::new(history)),
                    Some(Arc::new(root)),
                    Some(diagnostics),
                    Some(proposals),
                )
            }
            None => (None, None, None, None),
        };
        let state_placed = state
            .as_ref()
            .map(|root| Arc::new(Placed::new(&ctx, Arc::clone(root))));
        let sources = open_sources(&ctx, config.sources, &[], state_placed.as_deref())?;
        // Sources given by the host follow the rule of a table read from
        // machine state, refused at start rather than listed.
        if let Some(source) = sources.iter().find(|s| s.machine_state) {
            return Err(ConfigError::MachineState(source.id.to_string()));
        }
        if let Some(later) = sources.iter().find(|s| s.overlaps.is_some()) {
            let earlier = later.overlaps.as_ref().map(SourceId::to_string);
            return Err(ConfigError::Overlap(
                later.id.to_string(),
                earlier.unwrap_or_default(),
            ));
        }
        // What cannot be told counts as apart in a table read from machine
        // state. A given source adds a source, as a mount does, and so is
        // refused where its place against machine state or an earlier
        // given source cannot be told.
        for (index, source) in sources.iter().enumerate() {
            let Some(here) = source.placed.as_deref() else {
                continue;
            };
            let unknown = |other: &Placed| here.overlaps(&ctx, other) == Lies::Unknown;
            if state_placed.as_deref().is_some_and(unknown)
                || sources[..index]
                    .iter()
                    .filter_map(|s| s.placed.as_deref())
                    .any(unknown)
            {
                return Err(ConfigError::OverlapUnknown(source.id.to_string()));
            }
        }
        let machine = match (&config.workspace, &state) {
            (Some(workspace), Some(_)) => Some(Machine::new(workspace.clone())),
            (Some(_), None) => return Err(ConfigError::State),
            (None, _) => None,
        };
        let index = Arc::new(Index::default());
        let dropped = Arc::clone(&index);
        let held = Slot::default();
        let holding = held.clone();
        let notices = Arc::new(Queues::default());
        let told = Arc::clone(&notices);
        let watch = Watch::new(
            move |notice| told.deliver(notice),
            move |source, touch| {
                match touch {
                    // A watch that begins says nothing of what was indexed.
                    Touch::Began => {}
                    Touch::Changed(rels) | Touch::Same(rels) => dropped.changed(source, rels),
                    Touch::Lost => dropped.invalidate(source),
                }
                if source.is_main() {
                    holding.touch(touch);
                }
            },
        );
        let dispatcher = Dispatcher {
            sources: Arc::new(RwLock::new(Arc::new(sources))),
            machine,
            history,
            index,
            digests: Digests::new(),
            states: Known::new(),
            watch,
            held,
            notices,
            state,
            state_placed,
            diagnostics,
            proposals,
            rates: Mutex::new(HashMap::new()),
            clock,
            guests: RwLock::new(HashMap::new()),
            devices: RwLock::new(HashMap::new()),
            handlers: HANDLERS.iter().copied().collect(),
            minted: RwLock::new(HashMap::new()),
            // A host whose reader of standard error is gone loses the line;
            // a log never panics.
            log: Arc::new(|line: &str| {
                use std::io::Write as _;
                let _ = writeln!(std::io::stderr(), "{line}");
            }),
            reveal: None,
            query: None,
            listener_key: None,
            downloads: false,
        };
        dispatcher.refresh(&ctx);
        // The default workspace folder the host gave, where `sources.json`
        // names none or names it by the same path, refuses the process at start
        // where it is, is inside, or is around machine state, rather than
        // being listed; what cannot be told counts as apart, as in any
        // table read from machine state.
        if let Some(machine) = &dispatcher.machine {
            let sources = dispatcher.snapshot();
            if sources
                .iter()
                .any(|s| s.id.is_main() && s.machine_state && s.path == machine.workspace)
            {
                return Err(ConfigError::Workspace);
            }
        }
        Ok(dispatcher)
    }

    /// The time now, by the injected clock.
    pub(crate) fn now(&self) -> SystemTime {
        self.clock.now()
    }

    /// Whether one more diagnostic under `key` fits `DiagnosticsRateMax`
    /// this minute; the rest are dropped.
    pub(crate) fn diagnostic_allowed(&self, key: &str) -> bool {
        let minute = unix_ms(self.clock.now()) / 60_000;
        let mut rates = self.rates.lock().unwrap_or_else(PoisonError::into_inner);
        rates.retain(|_, (at, _)| *at == minute);
        let (_, count) = rates.entry(key.to_owned()).or_insert((minute, 0));
        if *count >= DIAGNOSTICS_RATE_MAX {
            return false;
        }
        *count += 1;
        true
    }

    /// Sends the core's log lines (internal errors) to `log` instead of
    /// standard error.
    pub fn with_log(self, log: impl Fn(&str) + Send + Sync + 'static) -> Dispatcher {
        Dispatcher {
            log: Arc::new(log),
            ..self
        }
    }

    /// Lets `artifact.reveal` ask the system, through `reveal`, to show a
    /// path — in the file manager, or in the application a bundle
    /// identifier names. Only the desktop's helper has a system to ask.
    pub fn with_reveal(
        self,
        reveal: impl Fn(&Path, Option<&str>) -> std::io::Result<()> + Send + Sync + 'static,
    ) -> Dispatcher {
        Dispatcher {
            reveal: Some(Arc::new(reveal)),
            ..self
        }
    }

    /// Lets `arti_query` run a statement through `query`, which starts
    /// `artidir-query` with the request it is given and answers what that
    /// program wrote, or an error of the kind `TimedOut` once it ended it
    /// for the time it took (decision 61). It asks its third argument while
    /// the program runs, and ends the program at the first no. The core
    /// starts no program.
    pub fn with_query(
        self,
        query: impl Fn(&[u8], Duration, &dyn Fn() -> bool) -> std::io::Result<Vec<u8>>
        + Send
        + Sync
        + 'static,
    ) -> Dispatcher {
        Dispatcher {
            query: Some(Arc::new(query)),
            ..self
        }
    }

    /// Gives a device added or renewed, beside its secret, the fingerprint
    /// of the key this machine's device listener proves itself with, which
    /// `key` reads, or why it cannot (decision 40): the pairing link carries
    /// both. The host that serves the listener keeps the key.
    pub fn with_listener_key(
        self,
        key: impl Fn() -> Result<String, String> + Send + Sync + 'static,
    ) -> Dispatcher {
        Dispatcher {
            listener_key: Some(Arc::new(key)),
            ..self
        }
    }

    /// Lets the read of one file, `file.read` with `download` and
    /// `arti_read`, have the system bring its content when it is not on
    /// this machine (`spec/refs-and-storage.md` §3). The desktop's helper
    /// and the device listener read for a person at a window.
    pub fn with_downloads(self) -> Dispatcher {
        Dispatcher {
            downloads: true,
            ..self
        }
    }

    /// Has history hold the version each app of the workspace has now of its
    /// own files, as the watch tells of changes, so that what is replaced
    /// on disk past the core can be put back (`spec/refs-and-storage.md`
    /// §8). One host on a machine holds them: the desktop's helper.
    pub fn with_holding(self) -> Dispatcher {
        if let Some(history) = &self.history {
            let sources = Arc::clone(&self.sources);
            self.held.fill(Holder::start(
                Arc::clone(history),
                Arc::clone(&self.index),
                Box::new(move || {
                    let sources = sources.read().unwrap_or_else(PoisonError::into_inner);
                    let main = sources.iter().find(|s| s.id.is_main())?;
                    Some((Arc::clone(main.root.as_ref()?), main.path.clone()))
                }),
                Arc::clone(&self.clock),
            ));
        }
        self
    }

    /// Answers one request from an authenticated principal: the text of one
    /// JSON-RPC 2.0 request or notification.
    pub fn call(&self, ctx: &Ctx, principal: &Principal, request: &str) -> Response {
        let envelope = match Envelope::parse(request) {
            Ok(envelope) => envelope,
            Err((id, error)) => return Response::error(id.unwrap_or("null"), &error),
        };
        let outcome = self.answer(ctx, principal, &envelope.method, envelope.params);
        match (envelope.id, outcome) {
            (None, _) => Response { text: None },
            (Some(id), Ok(result)) => Response::result(id.get(), &result),
            (Some(id), Err(error)) => Response::error(id.get(), &error),
        }
    }

    /// Answers `method` with `params`, the text of a JSON object, for a host
    /// in this process, by the steps a request takes: its result, or its
    /// error's `data`, each as the core's exact text on one line, as in a
    /// reply.
    pub fn invoke(
        &self,
        ctx: &Ctx,
        principal: &Principal,
        method: &str,
        params: &str,
    ) -> Result<Box<RawValue>, Box<RawValue>> {
        let outcome = match RawValue::from_string(params.to_owned()) {
            Ok(params) => self.answer(ctx, principal, method, Some(&params)),
            Err(_) => Err(RpcError::invalid_params("", "not JSON")),
        };
        // A reason and JSON texts always serialize; null is never reached.
        outcome.map(one_line).map_err(|error| {
            one_line(
                error
                    .data_text()
                    .unwrap_or_else(|| RawValue::NULL.to_owned()),
            )
        })
    }

    /// An answer of [`Dispatcher::invoke`] as values, as a host reads it:
    /// the result, or the error's `data`. A text that does not parse as a
    /// value — JSON nested deeper than `serde_json` reads — is the refusal
    /// `internal`, so a failure never reads as a result.
    pub fn values(answer: &Result<Box<RawValue>, Box<RawValue>>) -> Result<Value, Value> {
        let internal = || serde_json::json!({"reason": "internal"});
        match answer {
            Ok(result) => serde_json::from_str(result.get()).map_err(|_| internal()),
            Err(data) => Err(serde_json::from_str(data.get()).unwrap_or_else(|_| internal())),
        }
    }

    /// The handler's result. Everything runs under `catch_unwind`, and a
    /// panic or an internal error the handler did not log is logged here
    /// under a correlation id.
    fn answer(
        &self,
        ctx: &Ctx,
        principal: &Principal,
        method: &str,
        params: Option<&RawValue>,
    ) -> Result<Box<RawValue>, RpcError> {
        catch_unwind(AssertUnwindSafe(|| {
            self.dispatch(ctx, principal, method, params)
        }))
        .unwrap_or_else(|panic| {
            let message = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            Err(self.internal(&format!("panic in {method}: {message}")))
        })
        .map_err(|mut error| match error.take_unlogged() {
            Some(detail) => self.internal(&format!("{method}: {detail}")),
            None => error,
        })
    }

    fn dispatch(
        &self,
        ctx: &Ctx,
        principal: &Principal,
        method: &str,
        params: Option<&RawValue>,
    ) -> Result<Box<RawValue>, RpcError> {
        ctx.check().map_err(RpcError::stopped)?;
        self.refresh(ctx);
        let sources = self.snapshot();
        let method = METHODS
            .binary_search_by(|m| m.name.cmp(method))
            .ok()
            .and_then(|i| METHODS.get(i))
            .ok_or_else(RpcError::unknown_method)?;
        if self.guest_past(principal).is_some() && !past_may(method.name, params) {
            return Err(RpcError::past(None, None));
        }
        if !method.principals.contains(&principal.kind) {
            return Err(RpcError::forbidden(None, None));
        }
        let empty = RawValue::from_string("{}".to_owned())
            .map_err(|_| self.internal("the empty object"))?;
        let params = params.unwrap_or(&empty);
        let value: Value = serde_json::from_str(params.get())
            .map_err(|_| RpcError::invalid_params("", "not JSON"))?;
        let schema = Schema::embedded()
            .ok_or_else(|| self.internal("the embedded schema does not parse"))?;
        schema
            .check(method.name, &value)
            .map_err(|invalid| match invalid {
                Invalid::Params { pointer, message } => {
                    RpcError::invalid_params(&pointer, &message)
                }
                Invalid::Ref { .. } => RpcError::invalid_ref(),
            })?;
        let capability = self.capability_in(&sources, principal);
        if let MethodOp::Of(op) = method.op {
            let named = named_refs(&sources, schema, method.name, &value)?;
            if named.is_empty() {
                if !capability.allows(op) {
                    return Err(RpcError::forbidden(None, Some(op)));
                }
            } else {
                for target in &named {
                    // A write or a delete where it may propose the create
                    // may be one over its own proposed create; the handler
                    // judges which.
                    let proposes = || {
                        PROPOSING.contains(&method.name)
                            && (policy::check_propose(&capability, op, target, None).is_ok()
                                || (matches!(op, Op::Write | Op::Delete)
                                    && policy::check_propose(
                                        &capability,
                                        Op::Create,
                                        target,
                                        Some(policy::Makes::Files),
                                    )
                                    .is_ok()))
                    };
                    if policy::check(&capability, op, target).is_err() && !proposes() {
                        return Err(refused(ctx, &sources, &capability, target, op));
                    }
                }
            }
        }
        let handler = self
            .handlers
            .get(method.name)
            .ok_or_else(|| RpcError::unsupported("not implemented yet"))?;
        handler(&Call {
            ctx,
            principal,
            capability: &capability,
            params,
            method,
            dispatcher: self,
            sources: &sources,
        })
    }

    /// The capability of `principal`. The shell holds every op on every
    /// configured source, available or not, so a request on an unavailable
    /// source says `unavailable` rather than `forbidden`. Any other
    /// principal holds what was minted for it, and nothing otherwise.
    fn capability_in(&self, sources: &[Source], principal: &Principal) -> Capability {
        if principal.kind == PrincipalKind::Shell {
            return Capability::shell(sources.iter().map(|s| s.id.clone()));
        }
        self.minted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(principal)
            .cloned()
            .unwrap_or_else(|| Capability {
                principal: principal.clone(),
                grants: Vec::new(),
                hosts: Vec::new(),
                agent: None,
            })
    }

    /// Opens a guest instance under a fresh id for `opener`: its
    /// capability, the app folder or page it is, and the folder its page
    /// came from. Returns the id and the hosts the capability lets the
    /// guest reach. A device keeps at most `DeviceGuestsMax` open; past it
    /// the answer is `busy`.
    pub(crate) fn open_guest(
        &self,
        opener: &Principal,
        contract: impl FnOnce(Principal) -> Capability,
        app: Ref,
        folder: Option<crate::prefs::Identity>,
        past: Option<Past>,
    ) -> Result<(String, Vec<String>), RpcError> {
        let mut guests = self.guests.write().unwrap_or_else(PoisonError::into_inner);
        if opener.kind == PrincipalKind::Device {
            let open = guests.values().filter(|g| &g.opener == opener).count();
            if open >= crate::limits::as_usize::DEVICE_GUESTS_MAX {
                return Err(RpcError::busy("DeviceGuestsMax guests are open"));
            }
        }
        let instance = format!("g-{:016x}", random_u64());
        let capability = contract(Principal::guest(&instance));
        let hosts = capability.hosts.clone();
        self.mint(capability);
        guests.insert(
            instance.clone(),
            OpenGuest {
                app,
                folder,
                opener: opener.clone(),
                past,
                judged: None,
            },
        );
        Ok((instance, hosts))
    }

    /// Whether `principal` opened the guest instance `instance`, which is
    /// open.
    pub(crate) fn opened_by(&self, instance: &str, principal: &Principal) -> bool {
        self.guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(instance)
            .is_some_and(|g| &g.opener == principal)
    }

    /// Who opened the guest `instance`, while it is open.
    pub(crate) fn opener_of(&self, instance: &str) -> Option<Principal> {
        self.guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(instance)
            .map(|g| g.opener.clone())
    }

    /// The notifications `principal` receives from now on
    /// (`spec/api.md` §1, §4). A new receiver replaces the principal's
    /// earlier one; each holds at most 1,024 unread, and what does not fit
    /// is dropped, which the next generation shows.
    pub fn notifications(&self, principal: &Principal) -> Receiver<Notification> {
        self.notices.open(principal)
    }

    /// Ends what `principal` holds, as a host does when the channel that
    /// served it closes: its subscriptions, its notification queue, and any
    /// capability minted for it end at once; a guest instance is closed,
    /// and so is every guest a device opened. What other principals hold is
    /// left as it is.
    pub fn end(&self, principal: &Principal) {
        if principal.kind == PrincipalKind::Guest {
            self.close_guest(&principal.id);
            return;
        }
        if principal.kind == PrincipalKind::Device {
            let opened: Vec<String> = self
                .guests
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter(|(_, g)| &g.opener == principal)
                .map(|(instance, _)| instance.clone())
                .collect();
            for instance in opened {
                self.close_guest(&instance);
            }
            self.devices
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&principal.id);
        }
        self.watch.unsubscribe_all(principal);
        self.notices.close(principal);
        self.revoke(principal);
    }

    /// Closes a guest instance: its capability, its subscriptions, and its
    /// notifications end at once.
    pub(crate) fn close_guest(&self, instance: &str) {
        let principal = Principal::guest(instance);
        self.watch.unsubscribe_all(&principal);
        self.notices.close(&principal);
        self.revoke(&principal);
        self.guests
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(instance);
    }

    /// The folder the open guest `instance` holds for its request `name`
    /// now: none once the guest closed or the folder was taken back.
    pub(crate) fn guest_folder(&self, instance: &str, name: &str) -> Option<Ref> {
        self.minted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&Principal::guest(instance))
            .and_then(|capability| capability.folder(name))
    }

    /// The hosts the open guest `instance` may reach: those its capability
    /// was minted with when it opened. None once it closed.
    pub(crate) fn guest_hosts(&self, instance: &str) -> Option<Vec<String>> {
        self.minted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&Principal::guest(instance))
            .map(|capability| capability.hosts.clone())
    }

    /// The app folder or page of an open guest instance.
    pub(crate) fn guest_app(&self, principal: &Principal) -> Option<Ref> {
        if principal.kind != PrincipalKind::Guest {
            return None;
        }
        self.guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&principal.id)
            .map(|g| g.app.clone())
    }

    /// The moment an open guest of the past reads, given its principal;
    /// none for any other principal, and for a guest of now.
    pub(crate) fn guest_past(&self, principal: &Principal) -> Option<At> {
        if principal.kind != PrincipalKind::Guest {
            return None;
        }
        self.instance_past(&principal.id)
    }

    /// The moment the open guest instance `instance` reads, when it is a
    /// guest of the past.
    pub(crate) fn instance_past(&self, instance: &str) -> Option<At> {
        self.guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(instance)
            .and_then(|g| g.past.as_ref().map(|past| past.at))
    }

    /// The file the page of an open guest of the past opened with, given
    /// its principal; none for any other principal.
    pub(crate) fn guest_entry(&self, principal: &Principal) -> Option<Ref> {
        if principal.kind != PrincipalKind::Guest {
            return None;
        }
        self.guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&principal.id)
            .and_then(|g| g.past.as_ref().map(|past| past.entry.clone()))
    }

    /// The folder the page of an open guest instance came from, as its
    /// contract read it when it opened.
    pub(crate) fn guest_origin(&self, principal: &Principal) -> Option<crate::prefs::Identity> {
        if principal.kind != PrincipalKind::Guest {
            return None;
        }
        self.guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&principal.id)
            .and_then(|g| g.folder)
    }

    /// What `principal` was minted.
    #[cfg(test)]
    pub(crate) fn capability_of(&self, principal: &Principal) -> Capability {
        self.capability_in(&self.snapshot(), principal)
    }

    /// The named agent `principal` was minted as, if any.
    pub(crate) fn agent_of(&self, principal: &Principal) -> Option<crate::policy::Agent> {
        self.minted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(principal)
            .and_then(|capability| capability.agent.clone())
    }

    /// Changes the grants `principal` was minted, at once.
    pub(crate) fn change_minted(
        &self,
        principal: &Principal,
        change: impl FnOnce(&mut Vec<Grant>),
    ) {
        let mut minted = self.minted.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(capability) = minted.get_mut(principal) {
            change(&mut capability.grants);
        }
    }

    /// Whether `principal` names a principal this dispatcher knows: the
    /// shell, or one it minted and has not revoked.
    pub fn knows(&self, principal: &Principal) -> bool {
        principal.kind == PrincipalKind::Shell
            || self
                .minted
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(principal)
    }

    /// Gives a principal its capability (a guest instance's contract, the
    /// CLI's named Refs, an MCP client's grants), replacing any it held.
    pub(crate) fn mint(&self, capability: Capability) {
        self.minted
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(capability.principal.clone(), capability);
    }

    /// Ends, for every open guest of an app `of` holds, the grants that
    /// answer its request `bound` and hold any of `ops`
    /// (`spec/capabilities.md` §5): the user took the folder, the database,
    /// or the writing back, or chose another, which a guest holds once it
    /// opens again.
    pub(crate) fn unbind_guests(&self, of: impl Fn(&Ref) -> bool, bound: &Bound, ops: OpSet) {
        let instances: Vec<Principal> = self
            .guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, guest)| of(&guest.app))
            .map(|(instance, _)| Principal::guest(instance))
            .collect();
        let mut narrowed: Vec<Capability> = Vec::new();
        {
            let mut minted = self.minted.write().unwrap_or_else(PoisonError::into_inner);
            for instance in &instances {
                if let Some(capability) = minted.get_mut(instance) {
                    capability.unbind(bound, ops);
                    narrowed.push(capability.clone());
                }
            }
        }
        self.end_watches_outside(&narrowed);
    }

    /// The open guests of the device `opener` whose bound folders were not
    /// judged against `consents.json` as `now` tells it.
    pub(super) fn guests_unjudged(&self, opener: &Principal, now: Option<Stamp>) -> Vec<String> {
        self.guests
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, g)| &g.opener == opener && g.judged != Some(now))
            .map(|(instance, _)| instance.clone())
            .collect()
    }

    /// Ends, for each of `instances`, every bound folder and database that
    /// `bound` says no longer answers its request, for its app and the
    /// folder its page came from, and keeps `now` as what they were judged against.
    pub(super) fn judge_folders(
        &self,
        instances: &[String],
        now: Option<Stamp>,
        bound: impl Fn(&Ref, &Bound, Option<crate::prefs::Identity>, &Ref) -> bool,
    ) {
        let mut narrowed: Vec<Capability> = Vec::new();
        {
            let mut guests = self.guests.write().unwrap_or_else(PoisonError::into_inner);
            let mut minted = self.minted.write().unwrap_or_else(PoisonError::into_inner);
            for instance in instances {
                let Some(guest) = guests.get_mut(instance) else {
                    continue;
                };
                guest.judged = Some(now);
                let Some(capability) = minted.get_mut(&Principal::guest(instance)) else {
                    continue;
                };
                let held = capability.grants.len();
                capability.grants.retain(|grant| {
                    let at = Ref::new(grant.source.clone(), grant.root.clone());
                    grant
                        .bound
                        .as_ref()
                        .is_none_or(|of| bound(&guest.app, of, guest.folder, &at))
                });
                if capability.grants.len() != held {
                    narrowed.push(capability.clone());
                }
            }
        }
        self.end_watches_outside(&narrowed);
    }

    /// Ends every open guest's grants on `source` at once, a bound folder
    /// that lies in it among them (`spec/capabilities.md` §5), and every
    /// connected device's: the source is gone or its root changed, so its
    /// Refs name other files now.
    pub(crate) fn drop_source_from_guests(&self, source: &SourceId) {
        let narrowed: Vec<Capability> = {
            let mut minted = self.minted.write().unwrap_or_else(PoisonError::into_inner);
            minted
                .values_mut()
                .filter(|capability| {
                    matches!(
                        capability.principal.kind,
                        PrincipalKind::Guest | PrincipalKind::Device
                    )
                })
                .map(|capability| {
                    capability.drop_source(source);
                    capability.clone()
                })
                .collect()
        };
        self.end_watches_outside(&narrowed);
    }

    /// Ends each watch a guest made under a grant that just ended: what is
    /// left of its capability decides, so a watch its own folder or another
    /// grant still covers goes on (`spec/capabilities.md` §5).
    fn end_watches_outside(&self, narrowed: &[Capability]) {
        for capability in narrowed {
            self.watch.recheck(&capability.principal, &|r: &Ref| {
                policy::check(capability, Op::Watch, r).is_ok()
            });
        }
    }

    /// Takes a principal's capability away at once.
    pub(crate) fn revoke(&self, principal: &Principal) {
        self.minted
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(principal);
    }

    /// Logs `detail` under a fresh correlation id and returns `internal`.
    pub(crate) fn internal(&self, detail: &str) -> RpcError {
        let correlation = format!("{:016x}", random_u64());
        (self.log)(&format!("internal error {correlation}: {detail}"));
        RpcError::logged(&correlation)
    }

    /// Adds a handler for a test. Only a method of the table may have one.
    #[cfg(test)]
    pub(crate) fn with_handler(mut self, name: &'static str, handler: Handler) -> Dispatcher {
        assert!(
            METHODS.iter().any(|m| m.name == name),
            "{name} is not in the method table"
        );
        self.handlers.insert(name, handler);
        self
    }
}

/// A parsed request: its id (absent for a notification), method, and raw
/// params.
struct Envelope<'r> {
    id: Option<&'r RawValue>,
    method: String,
    params: Option<&'r RawValue>,
}

impl<'r> Envelope<'r> {
    /// Refuses anything but one JSON-RPC 2.0 object — text that is not JSON
    /// and batches too — with `invalid_request`, echoing the id when it can.
    fn parse(text: &'r str) -> Result<Envelope<'r>, (Option<&'r str>, RpcError)> {
        let invalid = |id: Option<&'r str>, why: &str| (id, RpcError::invalid_request(why));
        let members: BTreeMap<String, &'r RawValue> =
            serde_json::from_str(text).map_err(|_| invalid(None, "not one JSON object"))?;
        let id = match members.get("id") {
            None => None,
            Some(id) if is_id(id.get()) => Some(*id),
            Some(_) => return Err(invalid(None, "an id is a string, a number, or null")),
        };
        let id_text = id.map(RawValue::get);
        let version: Option<String> = members
            .get("jsonrpc")
            .and_then(|v| serde_json::from_str(v.get()).ok());
        if version.as_deref() != Some("2.0") {
            return Err(invalid(id_text, "jsonrpc must be \"2.0\""));
        }
        let method: String = members
            .get("method")
            .and_then(|m| serde_json::from_str(m.get()).ok())
            .ok_or_else(|| invalid(id_text, "method must be a string"))?;
        Ok(Envelope {
            id,
            method,
            params: members.get("params").copied(),
        })
    }
}

fn is_id(text: &str) -> bool {
    matches!(text.bytes().next(), Some(b'"' | b'-' | b'0'..=b'9')) || text == "null"
}

#[cfg(test)]
mod tests;
