//! `core/manifest`: the optional `arti.json` (`spec/format.md` §3–4, §7):
//! parse, validate, normalize, and ignore when invalid, with the issue codes
//! of §7 and `spec/limits.md`. Pure: `core/catalog` reads the file.
//!
//! A manifest is **valid**, **absent**, or **ignored**. An ignored manifest
//! leaves a folder exactly as if it had none and an app read-only. Manifest
//! text grants nothing: presentation fields decorate, `schemas` only narrow
//! writes, `network` and each of `folders` (§3.3) are requests, an agent's
//! card (§3.1) describes and reaches nothing, `tile`, `outbox`,
//! `waiting`, and `inbox` (§3.4, §3.5, §3.8) name files and folders in the
//! app's own `data/`, each of `catalog` (§3.6) is a request for one of the
//! core's lists, and each of `keys` (§3.9) a request for a key the user
//! named, at one of the app's own hosts. Unknown
//! fields are ignored, and the core never rewrites an existing manifest, so
//! they are preserved.

use crate::drawing::{self, Part};
use crate::limits::{
    DATABASES_MAX, FOLDERS_MAX, KEYS_MAX_PER_APP, MANIFEST_MAX_BYTES, MANIFEST_MAX_SCHEMAS,
    NETWORK_MAX_DOMAINS,
};
use crate::refs::{Ref, Rel};
use crate::schema::is_json;
use crate::scope::{Pattern, PatternError, fold};
use crate::shape::Shape;
use artidir_base::card::{self, Problem};
pub(crate) use artidir_base::card::{Agent, Expect, Place};
use artidir_base::grammar::is_host;
use artidir_base::jsontext::{Members, pointer_to as pointer};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

/// The manifest's file name, the only reserved portable name.
pub(crate) const FILE: &str = "arti.json";
/// The entry of an app whose valid manifest names none, or that has none.
pub(crate) const DEFAULT_ENTRY: &str = "app.html";
/// An app's data folder.
pub(crate) const DATA: &str = "data";

/// The portable icon names (`spec/format.md` §3, `core.contract`); an
/// unknown name falls back to the default icon.
pub(crate) const ICONS: [&str; 64] = [
    "app", "folder", "doc", "note", "book", "list", "check", "kanban", "calendar", "clock",
    "chart", "table", "flame", "star", "heart", "bolt", "leaf", "sun", "moon", "cloud", "home",
    "inbox", "tag", "search", "photo", "music", "video", "map", "cart", "money", "person",
    "people", "chat", "mail", "globe", "gear", "lock", "cup", "trophy", "code", "trend", "pie",
    "target", "flag", "bookmark", "pencil", "idea", "school", "pulse", "fitness", "travel", "gift",
    "key", "bell", "link", "paint", "camera", "news", "terminal", "work", "game", "food", "spark",
    "archive",
];

/// A shape an app's icon may be drawn in (`spec/format.md` §3.4).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct IconShape {
    pub(crate) name: &'static str,
    /// The most values it draws: of a longer list, the last.
    pub(crate) most: usize,
    /// The least a value is: -1 where a shape draws below its line.
    pub(crate) least: i8,
}

const fn shape(name: &'static str, most: usize, least: i8) -> IconShape {
    IconShape { name, most, least }
}

/// The shapes (`spec/format.md` §3.4, `core.contract`), in name order; an
/// unknown name leaves the app its glyph.
pub(crate) const ICON_SHAPES: [IconShape; 8] = [
    shape("bars", 7, -1),
    shape("cells", 7, 0),
    shape("curve", 24, 0),
    shape("grid", 16, 0),
    shape("line", 24, 0),
    shape("meters", 4, 0),
    shape("rings", 4, 0),
    shape("steps", 12, 0),
];

/// The shape a tile names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TileShape {
    Known(&'static IconShape),
    /// A name this format does not know: it draws nothing.
    Unknown,
}

impl TileShape {
    pub(crate) fn named(name: &str) -> TileShape {
        ICON_SHAPES
            .iter()
            .find(|shape| shape.name == name)
            .map_or(TileShape::Unknown, TileShape::Known)
    }
}

/// Names this format gives no meaning (`spec/format.md` §3): inert,
/// advisory `field_inert`.
const NO_MEANING: [&str; 10] = [
    "type", "data", "live", "protocol", "include", "exclude", "views", "view", "bridge", "source",
];
/// Fields that apply only to apps, and only to folders.
const APP_FIELDS: [&str; 12] = [
    "entry",
    "schemas",
    "network",
    "folders",
    "databases",
    "tile",
    "drawing",
    "outbox",
    "waiting",
    "inbox",
    "catalog",
    "keys",
];
const FOLDER_FIELDS: [&str; 2] = ["sort", "agent"];

/// Longest `name`, `desc`, `icon`, and each of the `tags`, in characters
/// (`schemas/arti.v2.schema.json`, `spec/format.md` §3).
const NAME_MAX_CHARS: usize = 200;
const DESC_MAX_CHARS: usize = 2000;
const ICON_MAX_CHARS: usize = 64;
const TAGS_MAX: usize = 32;
const TAG_MAX_CHARS: usize = 64;

/// A folder request (`spec/format.md` §3.3): a name of a lowercase letter
/// and up to 31 more letters, digits, or hyphens, and a `desc` of at most
/// 200 characters.
const FOLDER_NAME_MAX_BYTES: usize = 32;
const FOLDER_DESC_MAX_CHARS: usize = 200;

/// The lists an app's page may ask for in `catalog` (`spec/format.md`
/// §3.6), each by its name: what waits for the user, across the apps.
/// Another name is a list this format does not know yet, and is ignored.
pub(crate) const CATALOG_LISTS: [&str; 1] = ["waiting"];
/// A list request's `desc`, in characters.
const CATALOG_DESC_MAX_CHARS: usize = 200;

/// A key request's `desc` (`spec/format.md` §3.9), in characters.
const KEY_DESC_MAX_CHARS: usize = 200;

/// A database request's `desc` (`spec/format.md` §3.11), in characters.
const DATABASE_DESC_MAX_CHARS: usize = 200;

/// A tile's pointers (`spec/format.md` §3.4): at most 256 characters each,
/// `/line` and `/count` when the manifest names none.
const POINTER_MAX_CHARS: usize = 256;
const TILE_LINE: &str = "/line";
const TILE_COUNT: &str = "/count";
const TILE_VALUES: &str = "/values";
/// A shape's name, in characters.
const SHAPE_MAX_CHARS: usize = 64;

/// The one value of `waiting.answers` (`spec/format.md` §3.5): only a
/// window answers the app.
const ANSWERS_WINDOW: &str = "window";

/// The extensions of the files an app's inbox takes (`spec/format.md`
/// §3.8), the first when the manifest names none.
const INBOX_EXTS: [&str; 2] = ["txt", "md"];
/// An inbox's `desc`, in characters.
pub(crate) const INBOX_DESC_MAX_CHARS: usize = 200;

/// Issue codes (`spec/format.md` §7, `spec/limits.md`).
pub(crate) mod code {
    pub(crate) const JSON_INVALID: &str = "manifest_json_invalid";
    pub(crate) const VERSION_UNSUPPORTED: &str = "manifest_version_unsupported";
    pub(crate) const TOO_LARGE: &str = "manifest_too_large";
    pub(crate) const SCHEMAS_TOO_MANY: &str = "schemas_too_many";
    pub(crate) const NETWORK_TOO_MANY: &str = "network_too_many";
    pub(crate) const FOLDERS_TOO_MANY: &str = "folders_too_many";
    pub(crate) const KEYS_TOO_MANY: &str = "keys_too_many";
    pub(crate) const DATABASES_TOO_MANY: &str = "databases_too_many";
    pub(crate) const PATTERN_TOO_LONG: &str = "pattern_too_long";
    pub(crate) const PATH_INVALID: &str = "path_invalid";
    pub(crate) const PATTERN_INVALID: &str = "pattern_invalid";
    pub(crate) const NETWORK_INVALID: &str = "network_invalid";
    pub(crate) const FIELD_INVALID: &str = "field_invalid";
    pub(crate) const FIELD_INERT: &str = "field_inert";
    pub(crate) const DRAWING_INVALID: &str = "drawing_invalid";
    pub(crate) const SCHEMA_UNAVAILABLE: &str = "schema_unavailable";
}

/// A manifest's state (`spec/format.md` §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Valid,
    Absent,
    Ignored,
}

/// How much an issue matters (`spec/cli.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Severity {
    /// Ignores the manifest or blocks a write.
    Error,
    /// Degrades.
    Warning,
    /// Informational.
    Advisory,
}

/// One finding, with a JSON Pointer into the manifest when it has one, and
/// the URL it names when it names one: page text, as the entry gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Issue {
    pub(crate) code: &'static str,
    pub(crate) severity: Severity,
    pub(crate) at: Option<String>,
    pub(crate) url: Option<String>,
}

impl Issue {
    pub(crate) fn new(code: &'static str, severity: Severity, at: Option<String>) -> Issue {
        Issue {
            code,
            severity,
            at,
            url: None,
        }
    }

    pub(crate) fn error(code: &'static str, at: Option<String>) -> Issue {
        Issue::new(code, Severity::Error, at)
    }
}

/// How a folder sorts its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sort {
    Name,
    Modified,
    Kind,
}

impl Sort {
    fn parse(text: &str) -> Option<Sort> {
        match text {
            "name" => Some(Sort::Name),
            "modified" => Some(Sort::Modified),
            "kind" => Some(Sort::Kind),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Sort::Name => "name",
            Sort::Modified => "modified",
            Sort::Kind => "kind",
        }
    }
}

/// One request of `folders` (`spec/format.md` §3.3): the app's own name
/// for a folder it asks to read, or to read and write in. It grants
/// nothing; the user binds the name to a folder, and answers for the
/// writing apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderRequest {
    pub(crate) name: String,
    /// What the app wants the folder for: untrusted display text.
    pub(crate) desc: Option<String>,
    /// The folder the question offers first: a hint with no authority.
    pub(crate) suggest: Option<Ref>,
    /// Whether it asks to write there as well.
    pub(crate) write: bool,
}

/// One request of `catalog` (`spec/format.md` §3.6): a list the core
/// computes that the app asks to read on its page, by the list's name. It
/// grants nothing; the user grants it to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListRequest {
    /// One of [`CATALOG_LISTS`].
    pub(crate) name: &'static str,
    /// What the app wants the list for: untrusted display text.
    pub(crate) desc: Option<String>,
}

/// One request of `keys` (`spec/format.md` §3.9): the app's own name for
/// a key it asks to use at one of its own `network` hosts. It grants
/// nothing; the user binds one of the keys they named, for that host, to
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyRequest {
    pub(crate) name: String,
    /// The host the key is for: one of the manifest's `network` hosts.
    pub(crate) host: String,
    /// What the app wants the key for: untrusted display text.
    pub(crate) desc: Option<String>,
}

/// One request of `databases` (`spec/format.md` §3.11): the app's own name
/// for a SQLite database it asks to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatabaseRequest {
    pub(crate) name: String,
    /// What the app wants the database for: untrusted display text.
    pub(crate) desc: Option<String>,
    pub(crate) at: DatabaseAt,
}

/// Where a database an app asks for is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DatabaseAt {
    /// A file of the app's own, relative to its `data/`, which it reads as
    /// it reads the rest of its folder.
    Own(Rel),
    /// Another program's file, which the user binds to the name, with the
    /// file the question offers first: a hint with no authority.
    Chosen { suggest: Option<Ref> },
}

/// An app's `tile` (`spec/format.md` §3.4): a JSON file in its `data/`
/// and the pointers to one line, one count, and the values its icon is
/// drawn with in it. It grants nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tile {
    /// Relative to `data/`.
    pub(crate) file: Rel,
    /// A JSON Pointer to a string.
    pub(crate) line: String,
    /// A JSON Pointer to a whole number, or to an array whose length
    /// counts.
    pub(crate) count: String,
    /// A JSON Pointer to an array: what the shape is drawn with, and what
    /// lights the parts of the app's drawing.
    pub(crate) values: String,
    /// The shape the app's icon is drawn in when it has no drawing.
    pub(crate) shape: Option<TileShape>,
}

/// An app's `outbox` (`spec/format.md` §3.5): the folder in its `data/`
/// that holds one file for each thing the user asks of its agents, and the
/// file where whoever carries them out says what became of each. Both are
/// relative to `data/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outbox {
    pub(crate) folder: Rel,
    pub(crate) receipts: Option<Rel>,
}

/// What every SQLite 3 database file begins with.
pub(crate) const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// The write-ahead log SQLite keeps beside a database: what a program
/// commits lands there before it lands in the file.
pub(crate) const DATABASE_LOG: &str = "-wal";

/// What SQLite keeps beside a database, each by what it adds to the name.
pub(crate) const DATABASE_BESIDE: [&str; 3] = [DATABASE_LOG, "-shm", "-journal"];

/// An app's `waiting` (`spec/format.md` §3.5): the file in its `data/`
/// that lists what its agents wait for from the user, relative to
/// `data/`, and whether the app says that only a window answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) file: Rel,
    /// `"answers": "window"`: the core refuses an answer in the app's
    /// outbox from `mcp` and `cli`. It narrows who may write, and grants
    /// nothing.
    pub(crate) window: bool,
}

/// An app's `inbox` (`spec/format.md` §3.8): the folder in its `data/`,
/// by one segment, where it takes text from the user's other apps, one
/// file for each thing taken, and what it takes. It grants nothing and
/// narrows nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Inbox {
    /// One segment, relative to `data/`.
    pub(crate) folder: Rel,
    /// The extension of each file taken: one of [`INBOX_EXTS`].
    pub(crate) ext: &'static str,
    /// What the app takes: untrusted display text.
    pub(crate) desc: Option<String>,
}

/// One `schemas` entry: a pattern relative to `data/` and a schema file
/// relative to the app folder.
#[derive(Debug, Clone)]
pub(crate) struct Mapping {
    pub(crate) pattern: Pattern,
    pub(crate) schema: Rel,
    /// A schema inside `data/` is unavailable whatever it holds: an app
    /// must not be able to rewrite its own schema (`spec/format.md` §8).
    pub(crate) in_data: bool,
}

/// A manifest as the core reads it. Only a valid manifest carries fields.
#[derive(Debug, Clone)]
pub(crate) struct Manifest {
    pub(crate) state: State,
    pub(crate) issues: Vec<Issue>,
    /// `arti` as read, when it is 1 or 2.
    pub(crate) version: Option<u8>,
    pub(crate) name: Option<String>,
    pub(crate) desc: Option<String>,
    /// A portable icon name; an unknown one is left out.
    pub(crate) icon: Option<String>,
    /// `#rgb` or `#rrggbb` in lowercase; anything else is left out.
    pub(crate) accent: Option<String>,
    pub(crate) tags: Vec<String>,
    /// The entry the manifest names, if any.
    pub(crate) entry: Option<Rel>,
    /// In manifest order: the first key that matches a file applies.
    pub(crate) schemas: Vec<Mapping>,
    pub(crate) network: Vec<String>,
    /// The folders an app asks to read, in name order; inert on a folder.
    pub(crate) folders: Vec<FolderRequest>,
    /// The databases an app asks to read (`spec/format.md` §3.11), in name
    /// order; inert on a folder.
    pub(crate) databases: Vec<DatabaseRequest>,
    /// An app's tile; inert on a folder.
    pub(crate) tile: Option<Tile>,
    /// The parts of an app's own drawing (`spec/format.md` §3.10), none
    /// without one that can be drawn; inert on a folder.
    pub(crate) drawing: Vec<Part>,
    /// An app's outbox; inert on a folder.
    pub(crate) outbox: Option<Outbox>,
    /// What an app's agents wait for (`spec/format.md` §3.5); inert on a
    /// folder.
    pub(crate) waiting: Option<Waiting>,
    /// Where an app takes text (`spec/format.md` §3.8); inert on a folder.
    pub(crate) inbox: Option<Inbox>,
    /// The core's lists an app asks to read on its page
    /// (`spec/format.md` §3.6), in the order of [`CATALOG_LISTS`]; inert on
    /// a folder.
    pub(crate) catalog: Vec<ListRequest>,
    /// The keys an app asks to use (`spec/format.md` §3.9), in name order;
    /// inert on a folder.
    pub(crate) keys: Vec<KeyRequest>,
    pub(crate) sort: Option<Sort>,
    /// A folder's agent card; inert on an app.
    pub(crate) agent: Option<Agent>,
    /// The top-level member names, for the advisories that depend on the
    /// folder's kind.
    fields: Vec<String>,
}

impl Manifest {
    /// A folder without `arti.json`.
    pub(crate) fn absent() -> Manifest {
        Manifest::empty(State::Absent, Vec::new())
    }

    /// A manifest that exists but cannot be used, with its reason.
    pub(crate) fn ignored(issue: Issue) -> Manifest {
        Manifest::empty(State::Ignored, vec![issue])
    }

    fn empty(state: State, issues: Vec<Issue>) -> Manifest {
        Manifest {
            state,
            issues,
            version: None,
            name: None,
            desc: None,
            icon: None,
            accent: None,
            tags: Vec::new(),
            entry: None,
            schemas: Vec::new(),
            network: Vec::new(),
            folders: Vec::new(),
            databases: Vec::new(),
            tile: None,
            drawing: Vec::new(),
            outbox: None,
            waiting: None,
            inbox: None,
            catalog: Vec::new(),
            keys: Vec::new(),
            sort: None,
            agent: None,
            fields: Vec::new(),
        }
    }

    /// Parses and validates the bytes of an `arti.json`. Total: anything it
    /// cannot use makes the manifest ignored, with the issue that says why.
    pub(crate) fn parse(bytes: &[u8]) -> Manifest {
        if u64::try_from(bytes.len()).map_or(true, |len| len > MANIFEST_MAX_BYTES) {
            return Manifest::ignored(Issue::error(code::TOO_LARGE, None));
        }
        let Ok(members) = serde_json::from_slice::<Members>(bytes) else {
            return Manifest::ignored(Issue::error(code::JSON_INVALID, None));
        };
        let Some(members) = members.0 else {
            return Manifest::ignored(Issue::error(code::JSON_INVALID, None));
        };
        let mut manifest = Manifest::empty(State::Valid, Vec::new());
        manifest.fields = members.iter().map(|(k, _)| k.clone()).collect();
        let arti = members
            .iter()
            .find(|(key, _)| key == "arti")
            .and_then(|(_, raw)| serde_json::from_str::<Value>(raw.get()).ok());
        match arti.as_ref().and_then(Value::as_f64) {
            Some(2.0) => manifest.version = Some(2),
            _ => {
                let mut ignored = Manifest::ignored(Issue::error(
                    code::VERSION_UNSUPPORTED,
                    Some("/arti".to_owned()),
                ));
                ignored.fields.clear();
                return ignored;
            }
        }
        for (key, raw) in &members {
            manifest.field(key, raw);
        }
        manifest.apart();
        manifest.keys_at_own_hosts();
        if manifest
            .issues
            .iter()
            .any(|issue| issue.severity == Severity::Error)
        {
            let issues = std::mem::take(&mut manifest.issues);
            let mut ignored = Manifest::empty(State::Ignored, issues);
            ignored.version = Some(2);
            return ignored;
        }
        manifest
    }

    /// Reads one member of a v2 manifest.
    fn field(&mut self, key: &str, raw: &RawValue) {
        let at = Some(pointer(&[key]));
        let Ok(value) = serde_json::from_str::<Value>(raw.get()) else {
            self.issues.push(Issue::error(code::JSON_INVALID, at));
            return;
        };
        match key {
            "arti" => {}
            "name" => self.name = self.text(&value, NAME_MAX_CHARS, at),
            "desc" => self.desc = self.text(&value, DESC_MAX_CHARS, at),
            "icon" => {
                self.icon = self
                    .text(&value, ICON_MAX_CHARS, at)
                    .filter(|icon| ICONS.contains(&icon.as_str()));
            }
            "accent" => match value {
                Value::String(text) => self.accent = accent(&text),
                _ => self.issues.push(Issue::error(code::FIELD_INVALID, at)),
            },
            "tags" => self.tags(&value, at),
            "entry" => match value.as_str().map(Rel::parse) {
                Some(Ok(rel)) if !rel.is_root() => self.entry = Some(rel),
                _ => self.issues.push(Issue::error(code::PATH_INVALID, at)),
            },
            "schemas" => self.schemas(raw, at),
            "network" => self.network(&value, at),
            "folders" => self.folders(raw, at),
            "databases" => self.databases(raw, at),
            "tile" => self.tile(raw, at),
            // An icon is no reason to lock an app: a drawing that cannot be
            // drawn leaves it the icon it has without one.
            "drawing" => match drawing::parse(&value) {
                Ok(parts) => self.drawing = parts,
                Err(at) => self.issues.push(Issue::new(
                    code::DRAWING_INVALID,
                    Severity::Advisory,
                    Some(at),
                )),
            },
            "outbox" => self.outbox(raw, at),
            "waiting" => self.waiting(raw, at),
            "inbox" => self.inbox(raw, at),
            "catalog" => self.catalog(raw, at),
            "keys" => self.keys(raw, at),
            "sort" => match value.as_str().and_then(Sort::parse) {
                Some(sort) => self.sort = Some(sort),
                None => self.issues.push(Issue::error(code::FIELD_INVALID, at)),
            },
            "agent" => self.agent(raw),
            _ if NO_MEANING.contains(&key) => {
                self.issues
                    .push(Issue::new(code::FIELD_INERT, Severity::Advisory, at));
            }
            _ => {}
        }
    }

    /// A string of at most `max` characters.
    fn text(&mut self, value: &Value, max: usize, at: Option<String>) -> Option<String> {
        match value.as_str() {
            Some(text) if text.chars().count() <= max => Some(text.to_owned()),
            _ => {
                self.issues.push(Issue::error(code::FIELD_INVALID, at));
                None
            }
        }
    }

    fn tags(&mut self, value: &Value, at: Option<String>) {
        match strings(value, TAGS_MAX, TAG_MAX_CHARS) {
            Some(tags) => self.tags = tags,
            None => self.issues.push(Issue::error(code::FIELD_INVALID, at)),
        }
    }

    /// The members of the object `raw`, in order, each named once; none,
    /// with an issue at `at`, when it is not an object (`field_invalid`)
    /// or names a member twice (`json_invalid`, as at the top).
    fn members(
        &mut self,
        raw: &RawValue,
        at: &Option<String>,
    ) -> Option<Vec<(String, Box<RawValue>)>> {
        match serde_json::from_str::<Members>(raw.get()) {
            Ok(Members(Some(members))) => Some(members),
            Ok(Members(None)) => {
                self.issues
                    .push(Issue::error(code::FIELD_INVALID, at.clone()));
                None
            }
            Err(_) => {
                self.issues
                    .push(Issue::error(code::JSON_INVALID, at.clone()));
                None
            }
        }
    }

    /// An agent's card (`spec/format.md` §3.1), read by `base/card`: each
    /// of its problems is an issue, in order.
    fn agent(&mut self, raw: &RawValue) {
        let (agent, problems) = card::parse(raw);
        for problem in problems {
            let (code, at) = match problem {
                Problem::Json(at) => (code::JSON_INVALID, at),
                Problem::Field(at) => (code::FIELD_INVALID, at),
                Problem::Path(at) => (code::PATH_INVALID, at),
            };
            self.issues.push(Issue::error(code, Some(at)));
        }
        self.agent = agent;
    }

    fn schemas(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.members(raw, &at) else {
            return;
        };
        if u64::try_from(members.len()).map_or(true, |n| n > MANIFEST_MAX_SCHEMAS) {
            self.issues.push(Issue::error(code::SCHEMAS_TOO_MANY, at));
            return;
        }
        for (key, value) in &members {
            let at = Some(pointer(&["schemas", key]));
            let pattern = match Pattern::parse(key) {
                Ok(pattern) => Some(pattern),
                Err(PatternError::TooLong) => {
                    self.issues
                        .push(Issue::error(code::PATTERN_TOO_LONG, at.clone()));
                    None
                }
                Err(PatternError::Invalid) => {
                    self.issues
                        .push(Issue::error(code::PATTERN_INVALID, at.clone()));
                    None
                }
            };
            let schema = serde_json::from_str::<Value>(value.get())
                .ok()
                .and_then(|v| v.as_str().map(Rel::parse))
                .and_then(Result::ok)
                .filter(|rel| !rel.is_root());
            let Some(schema) = schema else {
                self.issues.push(Issue::error(code::PATH_INVALID, at));
                continue;
            };
            let in_data = in_data(&schema);
            if in_data {
                self.issues
                    .push(Issue::new(code::SCHEMA_UNAVAILABLE, Severity::Warning, at));
            }
            if let Some(pattern) = pattern {
                self.schemas.push(Mapping {
                    pattern,
                    schema,
                    in_data,
                });
            }
        }
    }

    fn network(&mut self, value: &Value, at: Option<String>) {
        let Some(items) = value.as_array() else {
            self.issues.push(Issue::error(code::NETWORK_INVALID, at));
            return;
        };
        if u64::try_from(items.len()).map_or(true, |n| n > NETWORK_MAX_DOMAINS) {
            self.issues.push(Issue::error(code::NETWORK_TOO_MANY, at));
            return;
        }
        for (i, item) in items.iter().enumerate() {
            match item.as_str().filter(|host| is_host(host)) {
                Some(host) => self.network.push(host.to_owned()),
                None => self.issues.push(Issue::error(
                    code::NETWORK_INVALID,
                    Some(pointer(&["network", &i.to_string()])),
                )),
            }
        }
    }

    /// `folders` (`spec/format.md` §3.3): at most `FoldersMax` requests,
    /// each an object under the app's name for it. Unknown members of a
    /// request are ignored; a name or a member given twice makes the
    /// manifest invalid JSON, as at the top.
    fn folders(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.members(raw, &at) else {
            return;
        };
        if u64::try_from(members.len()).map_or(true, |n| n > FOLDERS_MAX) {
            self.issues.push(Issue::error(code::FOLDERS_TOO_MANY, at));
            return;
        }
        let mut requests = Vec::new();
        for (name, raw) in &members {
            let at = |member: Option<&str>| {
                let mut path = vec!["folders", name.as_str()];
                path.extend(member);
                Some(pointer(&path))
            };
            if !is_folder_name(name) {
                self.issues
                    .push(Issue::error(code::FIELD_INVALID, at(None)));
                continue;
            }
            let Some(fields) = self.members(raw, &at(None)) else {
                continue;
            };
            let mut request = FolderRequest {
                name: name.clone(),
                desc: None,
                suggest: None,
                write: false,
            };
            let before = self.issues.len();
            for (key, raw) in &fields {
                let Ok(value) = serde_json::from_str::<Value>(raw.get()) else {
                    self.issues
                        .push(Issue::error(code::JSON_INVALID, at(Some(key))));
                    continue;
                };
                match key.as_str() {
                    "desc" => {
                        request.desc = self.text(&value, FOLDER_DESC_MAX_CHARS, at(Some(key)))
                    }
                    "suggest" => {
                        let suggest = value
                            .as_str()
                            .and_then(|text| Ref::parse(text).ok())
                            .filter(|folder| !folder.rel().is_root());
                        match suggest {
                            Some(folder) => request.suggest = Some(folder),
                            None => self
                                .issues
                                .push(Issue::error(code::PATH_INVALID, at(Some(key)))),
                        }
                    }
                    "write" => match value.as_bool() {
                        Some(write) => request.write = write,
                        None => self
                            .issues
                            .push(Issue::error(code::FIELD_INVALID, at(Some(key)))),
                    },
                    _ => {}
                }
            }
            if self.issues.len() == before {
                requests.push(request);
            }
        }
        requests.sort_by(|a, b| a.name.cmp(&b.name));
        self.folders = requests;
    }

    /// `databases` (`spec/format.md` §3.11): at most `DatabasesMax`
    /// requests, each an object under the app's name for it. One with
    /// `file` is the app's own, a path in its `data/`, and is suggested
    /// nowhere else; one without is another program's. Unknown members of a
    /// request are ignored; a name or a member given twice makes the
    /// manifest invalid JSON, as at the top.
    fn databases(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.members(raw, &at) else {
            return;
        };
        if u64::try_from(members.len()).map_or(true, |n| n > DATABASES_MAX) {
            self.issues.push(Issue::error(code::DATABASES_TOO_MANY, at));
            return;
        }
        let mut requests = Vec::new();
        for (name, raw) in &members {
            let at = |member: Option<&str>| {
                let mut path = vec!["databases", name.as_str()];
                path.extend(member);
                pointer(&path)
            };
            if !is_folder_name(name) {
                self.issues
                    .push(Issue::error(code::FIELD_INVALID, Some(at(None))));
                continue;
            }
            let Some(fields) = self.members(raw, &Some(at(None))) else {
                continue;
            };
            let before = self.issues.len();
            let (mut desc, mut file, mut suggest) = (None, None, None);
            for (key, raw) in &fields {
                let at = at(Some(key));
                let Ok(value) = serde_json::from_str::<Value>(raw.get()) else {
                    self.issues.push(Issue::error(code::JSON_INVALID, Some(at)));
                    continue;
                };
                match key.as_str() {
                    "desc" => desc = self.text(&value, DATABASE_DESC_MAX_CHARS, Some(at)),
                    "file" => file = self.data_path(&value, false, at),
                    "suggest" => {
                        suggest = value
                            .as_str()
                            .and_then(|text| Ref::parse(text).ok())
                            .filter(|file| !file.rel().is_root());
                        if suggest.is_none() {
                            self.issues.push(Issue::error(code::PATH_INVALID, Some(at)));
                        }
                    }
                    _ => {}
                }
            }
            if file.is_some() && suggest.is_some() {
                self.issues
                    .push(Issue::error(code::FIELD_INVALID, Some(at(Some("suggest")))));
            }
            if self.issues.len() == before {
                requests.push(DatabaseRequest {
                    name: name.clone(),
                    desc,
                    at: file.map_or(DatabaseAt::Chosen { suggest }, DatabaseAt::Own),
                });
            }
        }
        requests.sort_by(|a, b| a.name.cmp(&b.name));
        self.databases = requests;
    }

    /// The members of the object `raw` at `/<field>`, each read as a JSON
    /// value with the pointer to it; none, with an issue, when it is not an
    /// object or names a member twice. Unknown members are the caller's to
    /// ignore.
    fn object(&mut self, field: &str, raw: &RawValue) -> Option<Vec<(String, Value, String)>> {
        let members = self.members(raw, &Some(pointer(&[field])))?;
        let mut read = Vec::new();
        for (key, raw) in members {
            let at = pointer(&[field, &key]);
            match serde_json::from_str::<Value>(raw.get()) {
                Ok(value) => read.push((key, value, at)),
                Err(_) => self.issues.push(Issue::error(code::JSON_INVALID, Some(at))),
            }
        }
        Some(read)
    }

    /// A path relative to `data/` (`spec/format.md` §5), which names a
    /// JSON file when `json`: `path_invalid` for what is no such path,
    /// `field_invalid` for a name that does not end in `.json`.
    fn data_path(&mut self, value: &Value, json: bool, at: String) -> Option<Rel> {
        let rel = value
            .as_str()
            .and_then(|text| Rel::parse(text).ok())
            .filter(|rel| !rel.is_root());
        let Some(rel) = rel else {
            self.issues.push(Issue::error(code::PATH_INVALID, Some(at)));
            return None;
        };
        if json && !rel.name().is_some_and(is_json) {
            self.issues
                .push(Issue::error(code::FIELD_INVALID, Some(at)));
            return None;
        }
        Some(rel)
    }

    /// `tile` (`spec/format.md` §3.4): a JSON file in `data/` and JSON
    /// Pointers into it, `/line`, `/count`, and `/values` when it names
    /// none, and the shape the values are drawn in.
    fn tile(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.object("tile", raw) else {
            return;
        };
        let before = self.issues.len();
        let mut file = None;
        let mut line = TILE_LINE.to_owned();
        let mut count = TILE_COUNT.to_owned();
        let mut values = TILE_VALUES.to_owned();
        let mut shape = None;
        for (key, value, at) in members {
            match key.as_str() {
                "file" => file = self.data_path(&value, true, at),
                "line" | "count" | "values" => {
                    match (key.as_str(), value.as_str().filter(|text| is_pointer(text))) {
                        ("line", Some(text)) => line = text.to_owned(),
                        ("count", Some(text)) => count = text.to_owned(),
                        (_, Some(text)) => values = text.to_owned(),
                        (_, None) => self
                            .issues
                            .push(Issue::error(code::FIELD_INVALID, Some(at))),
                    }
                }
                // An unknown name fails nothing, as an unknown icon's.
                "shape" => {
                    shape = self
                        .text(&value, SHAPE_MAX_CHARS, Some(at))
                        .map(|name| TileShape::named(&name));
                }
                _ => {}
            }
        }
        match file {
            Some(file) if self.issues.len() == before => {
                self.tile = Some(Tile {
                    file,
                    line,
                    count,
                    values,
                    shape,
                });
            }
            None if self.issues.len() == before => {
                self.issues.push(Issue::error(code::FIELD_INVALID, at));
            }
            _ => {}
        }
    }

    /// `outbox` (`spec/format.md` §3.5): a folder in `data/` and,
    /// optionally, the receipts file.
    fn outbox(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.object("outbox", raw) else {
            return;
        };
        let before = self.issues.len();
        let mut folder = None;
        let mut receipts = None;
        for (key, value, at) in members {
            match key.as_str() {
                "folder" => folder = self.data_path(&value, false, at),
                "receipts" => receipts = self.data_path(&value, true, at),
                _ => {}
            }
        }
        match folder {
            Some(folder) if self.issues.len() == before => {
                self.outbox = Some(Outbox { folder, receipts });
            }
            None if self.issues.len() == before => {
                self.issues.push(Issue::error(code::FIELD_INVALID, at));
            }
            _ => {}
        }
    }

    /// `waiting` (`spec/format.md` §3.5): a JSON file in `data/`, and
    /// `answers`, which only `"window"` may be: a value this format does
    /// not know would lift nothing it names, so it fails closed.
    fn waiting(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.object("waiting", raw) else {
            return;
        };
        let before = self.issues.len();
        let mut file = None;
        let mut window = false;
        for (key, value, at) in members {
            match key.as_str() {
                "file" => file = self.data_path(&value, true, at),
                "answers" if value.as_str() == Some(ANSWERS_WINDOW) => window = true,
                "answers" => self
                    .issues
                    .push(Issue::error(code::FIELD_INVALID, Some(at))),
                _ => {}
            }
        }
        match file {
            Some(file) if self.issues.len() == before => {
                self.waiting = Some(Waiting { file, window });
            }
            None if self.issues.len() == before => {
                self.issues.push(Issue::error(code::FIELD_INVALID, at));
            }
            _ => {}
        }
    }

    /// `inbox` (`spec/format.md` §3.8): a folder in `data/` by one segment,
    /// `ext`, which only `txt` or `md` may be, and `desc`. An extension
    /// this format does not know would name files no reader expects, so
    /// it fails closed.
    fn inbox(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.object("inbox", raw) else {
            return;
        };
        let before = self.issues.len();
        let mut folder = None;
        let mut ext = INBOX_EXTS[0];
        let mut desc = None;
        for (key, value, at) in members {
            match key.as_str() {
                "folder" => {
                    folder = self.data_path(&value, false, at.clone());
                    if folder.as_ref().is_some_and(|f| f.segments().count() != 1) {
                        folder = None;
                        self.issues
                            .push(Issue::error(code::FIELD_INVALID, Some(at)));
                    }
                }
                "ext" => match value
                    .as_str()
                    .and_then(|text| INBOX_EXTS.iter().copied().find(|known| *known == text))
                {
                    Some(known) => ext = known,
                    None => self
                        .issues
                        .push(Issue::error(code::FIELD_INVALID, Some(at))),
                },
                "desc" => desc = self.text(&value, INBOX_DESC_MAX_CHARS, Some(at)),
                _ => {}
            }
        }
        match folder {
            Some(folder) if self.issues.len() == before => {
                self.inbox = Some(Inbox { folder, ext, desc });
            }
            None if self.issues.len() == before => {
                self.issues.push(Issue::error(code::FIELD_INVALID, at));
            }
            _ => {}
        }
    }

    /// `catalog` (`spec/format.md` §3.6): the lists the app asks to read
    /// on its page, each an object under the list's name with an optional
    /// `desc`. A name this format does not know, and other members of a
    /// request, are ignored; a name or a member given twice makes the
    /// manifest invalid JSON, as at the top.
    fn catalog(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.members(raw, &at) else {
            return;
        };
        let mut lists = Vec::new();
        for (name, raw) in &members {
            let Some(name) = CATALOG_LISTS
                .iter()
                .copied()
                .find(|known| *known == name.as_str())
            else {
                continue;
            };
            let Some(fields) = self.members(raw, &Some(pointer(&["catalog", name]))) else {
                continue;
            };
            let mut request = ListRequest { name, desc: None };
            for (key, raw) in &fields {
                let at = Some(pointer(&["catalog", name, key]));
                let Ok(value) = serde_json::from_str::<Value>(raw.get()) else {
                    self.issues.push(Issue::error(code::JSON_INVALID, at));
                    continue;
                };
                if key == "desc" {
                    request.desc = self.text(&value, CATALOG_DESC_MAX_CHARS, at);
                }
            }
            lists.push(request);
        }
        lists.sort_by_key(|request| CATALOG_LISTS.iter().position(|n| *n == request.name));
        self.catalog = lists;
    }

    /// `keys` (`spec/format.md` §3.9): at most `KeysMaxPerApp` requests,
    /// each an object under the app's name for the key, with its `host`
    /// and an optional `desc`. Unknown members of a request are ignored; a
    /// name or a member given twice makes the manifest invalid JSON, as at
    /// the top. Whether each host is one of `network`'s is judged once
    /// every member is read (`keys_at_own_hosts`).
    fn keys(&mut self, raw: &RawValue, at: Option<String>) {
        let Some(members) = self.members(raw, &at) else {
            return;
        };
        if u64::try_from(members.len()).map_or(true, |n| n > KEYS_MAX_PER_APP) {
            self.issues.push(Issue::error(code::KEYS_TOO_MANY, at));
            return;
        }
        let mut requests = Vec::new();
        for (name, raw) in &members {
            let at = |member: Option<&str>| {
                let mut path = vec!["keys", name.as_str()];
                path.extend(member);
                Some(pointer(&path))
            };
            if !is_folder_name(name) {
                self.issues
                    .push(Issue::error(code::FIELD_INVALID, at(None)));
                continue;
            }
            let Some(fields) = self.members(raw, &at(None)) else {
                continue;
            };
            let before = self.issues.len();
            let (mut host, mut desc) = (None, None);
            for (key, raw) in &fields {
                let Ok(value) = serde_json::from_str::<Value>(raw.get()) else {
                    self.issues
                        .push(Issue::error(code::JSON_INVALID, at(Some(key))));
                    continue;
                };
                match key.as_str() {
                    "host" => match value.as_str().filter(|text| is_host(text)) {
                        Some(text) => host = Some(text.to_owned()),
                        None => self
                            .issues
                            .push(Issue::error(code::FIELD_INVALID, at(Some(key)))),
                    },
                    "desc" => desc = self.text(&value, KEY_DESC_MAX_CHARS, at(Some(key))),
                    _ => {}
                }
            }
            if self.issues.len() != before {
                continue;
            }
            match host {
                Some(host) => requests.push(KeyRequest {
                    name: name.clone(),
                    host,
                    desc,
                }),
                None => self
                    .issues
                    .push(Issue::error(code::FIELD_INVALID, at(None))),
            }
        }
        requests.sort_by(|a, b| a.name.cmp(&b.name));
        self.keys = requests;
    }

    /// Holds each key to one of the app's own hosts (`spec/format.md`
    /// §3.9): a key adds a credential, and no reach, so one for a host
    /// `network` does not list makes the manifest invalid.
    fn keys_at_own_hosts(&mut self) {
        let strays: Vec<String> = self
            .keys
            .iter()
            .filter(|key| !self.network.contains(&key.host))
            .map(|key| pointer(&["keys", &key.name, "host"]))
            .collect();
        for at in strays {
            self.issues
                .push(Issue::error(code::FIELD_INVALID, Some(at)));
        }
    }

    /// Holds the receipts file and the waiting file apart
    /// (`spec/format.md` §3.5): each lies outside the outbox folder, and
    /// they are not one file, in any spelling a filesystem may treat as the
    /// same. Otherwise one file would have two shapes. And the inbox is not
    /// the outbox folder (§3.8), where a text file is no outbox file and
    /// every one taken would be refused.
    fn apart(&mut self) {
        let folder = self
            .outbox
            .as_ref()
            .map(|outbox| fold(outbox.folder.as_str()));
        let inside = |file: &Rel| {
            folder.as_ref().is_some_and(|folder| {
                fold(file.as_str())
                    .strip_prefix(folder.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
        };
        let receipts = self
            .outbox
            .as_ref()
            .and_then(|outbox| outbox.receipts.as_ref());
        if receipts.is_some_and(inside) {
            self.issues.push(Issue::error(
                code::FIELD_INVALID,
                Some(pointer(&["outbox", "receipts"])),
            ));
        }
        let same = |file: &Rel| receipts.is_some_and(|r| fold(r.as_str()) == fold(file.as_str()));
        if self
            .waiting
            .as_ref()
            .is_some_and(|waiting| inside(&waiting.file) || same(&waiting.file))
        {
            self.issues.push(Issue::error(
                code::FIELD_INVALID,
                Some(pointer(&["waiting", "file"])),
            ));
        }
        if self
            .inbox
            .as_ref()
            .is_some_and(|inbox| inside(&inbox.folder))
        {
            self.issues.push(Issue::error(
                code::FIELD_INVALID,
                Some(pointer(&["inbox", "folder"])),
            ));
        }
    }

    /// The shape that applies to `rel`, a file's rel relative to `data/`
    /// (`spec/format.md` §3.5): the receipts file, the waiting file, or a
    /// `.json` file directly in the outbox folder, in any spelling a
    /// filesystem may treat as the same, since a shape only narrows.
    pub(crate) fn shape_for(&self, rel: &str) -> Option<Shape> {
        if self.outbox.is_none() && self.waiting.is_none() {
            return None;
        }
        let rel = fold(rel);
        let is = |file: &Rel| fold(file.as_str()) == rel;
        if self
            .waiting
            .as_ref()
            .is_some_and(|waiting| is(&waiting.file))
        {
            return Some(Shape::Waiting);
        }
        let outbox = self.outbox.as_ref()?;
        if outbox.receipts.as_ref().is_some_and(is) {
            return Some(Shape::Receipts);
        }
        let (folder, name) = rel.rsplit_once('/')?;
        (folder == fold(outbox.folder.as_str()) && name.ends_with(".json")).then_some(Shape::Outbox)
    }

    /// Whether `rel`, a rel relative to `data/`, lies in the outbox folder
    /// or is it, and is no outbox file: not a `.json` file directly in that
    /// folder (`spec/format.md` §3.5). An outbox holds its files and
    /// nothing else, so no write makes such a path. Compared in any
    /// spelling a filesystem may treat as the same, since it only narrows.
    pub(crate) fn stray_in_outbox(&self, rel: &str) -> bool {
        let Some(outbox) = &self.outbox else {
            return false;
        };
        let folder = fold(outbox.folder.as_str());
        let rel = fold(rel);
        match rel.strip_prefix(folder.as_str()) {
            Some("") => true,
            Some(rest) => rest
                .strip_prefix('/')
                .is_some_and(|name| name.contains('/') || !name.ends_with(".json")),
            None => false,
        }
    }

    /// Whether `rel`, a rel relative to `data/`, is one that another app's
    /// page never writes (`spec/capabilities.md` §4): what this app asks
    /// its agents, what answers or tells it, what it is sent, and a
    /// database of its own, which a program fills, with the files SQLite
    /// keeps beside it. In any spelling a filesystem may treat as the same,
    /// since it only narrows.
    pub(crate) fn speaks_for_it(&self, rel: &str) -> bool {
        let rel = fold(rel);
        let is = |file: &Rel| fold(file.as_str()) == rel;
        let holds = |folder: &Rel| {
            rel.strip_prefix(fold(folder.as_str()).as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        self.waiting.as_ref().is_some_and(|w| is(&w.file))
            || self.inbox.as_ref().is_some_and(|i| holds(&i.folder))
            || self
                .outbox
                .as_ref()
                .is_some_and(|o| holds(&o.folder) || o.receipts.as_ref().is_some_and(is))
            || self.databases.iter().any(|d| match &d.at {
                DatabaseAt::Own(file) => rel
                    .strip_prefix(fold(file.as_str()).as_str())
                    .is_some_and(|beside| beside.is_empty() || DATABASE_BESIDE.contains(&beside)),
                DatabaseAt::Chosen { .. } => false,
            })
    }

    /// The entry of an app in this folder: the one a valid manifest names,
    /// else `app.html`.
    pub(crate) fn entry(&self) -> Rel {
        match (&self.state, &self.entry) {
            (State::Valid, Some(entry)) => entry.clone(),
            _ => Rel::parse(DEFAULT_ENTRY).unwrap_or_else(|_| Rel::root()),
        }
    }

    /// The mapping that applies to `rel`, a file's rel relative to `data/`:
    /// the first key in manifest order that matches it in any spelling a
    /// filesystem may treat as the same, since a schema only narrows.
    pub(crate) fn schema_for(&self, rel: &str) -> Option<&Mapping> {
        self.schemas
            .iter()
            .find(|mapping| mapping.pattern.matches_any_spelling(rel))
    }

    /// The issues, with the advisories that depend on the folder's kind:
    /// app fields on a folder and folder fields on an app are inert.
    pub(crate) fn issues_for(&self, app: bool) -> Vec<Issue> {
        let mut issues = self.issues.clone();
        if self.state == State::Valid {
            let inert: &[&str] = if app { &FOLDER_FIELDS } else { &APP_FIELDS };
            for field in self.fields.iter().filter(|f| inert.contains(&f.as_str())) {
                issues.push(Issue::new(
                    code::FIELD_INERT,
                    Severity::Advisory,
                    Some(pointer(&[field])),
                ));
            }
        }
        issues
    }

    /// The valid manifest as the core reads it: defaults applied, unknown
    /// and inert fields left out (`sort` and an agent's card on an app;
    /// every app field on a folder: `entry`, `schemas`, `network`,
    /// `folders`, `databases`, `tile`, `drawing`, `outbox`, `waiting`,
    /// `inbox`, `catalog`, and `keys`), `schemas` as an ordered list. None
    /// unless valid
    /// (`spec/format.md` §3, `spec/api.md` §3).
    pub(crate) fn normalized(&self, app: bool) -> Option<Map<String, Value>> {
        if self.state != State::Valid {
            return None;
        }
        let mut out = Map::new();
        out.insert("arti".to_owned(), Value::from(2));
        let mut text = |key: &str, value: &Option<String>| {
            if let Some(value) = value {
                out.insert(key.to_owned(), Value::from(value.clone()));
            }
        };
        text("name", &self.name);
        text("desc", &self.desc);
        text("icon", &self.icon);
        text("accent", &self.accent);
        out.insert("tags".to_owned(), Value::from(self.tags.clone()));
        if app {
            out.insert("entry".to_owned(), Value::from(self.entry().to_string()));
            let schemas = self
                .schemas
                .iter()
                .map(|m| {
                    let mut entry = Map::new();
                    entry.insert("match".to_owned(), Value::from(m.pattern.as_str()));
                    entry.insert("schema".to_owned(), Value::from(m.schema.to_string()));
                    Value::Object(entry)
                })
                .collect();
            out.insert("schemas".to_owned(), Value::Array(schemas));
            out.insert("network".to_owned(), Value::from(self.network.clone()));
        }
        if app && !self.folders.is_empty() {
            let folders = self
                .folders
                .iter()
                .map(|request| {
                    let mut entry = Map::new();
                    entry.insert("name".to_owned(), Value::from(request.name.clone()));
                    if let Some(desc) = &request.desc {
                        entry.insert("desc".to_owned(), Value::from(desc.clone()));
                    }
                    if let Some(suggest) = &request.suggest {
                        entry.insert("suggest".to_owned(), Value::from(suggest.to_string()));
                    }
                    if request.write {
                        entry.insert("write".to_owned(), Value::from(true));
                    }
                    Value::Object(entry)
                })
                .collect();
            out.insert("folders".to_owned(), Value::Array(folders));
        }
        if app && !self.databases.is_empty() {
            let databases = self
                .databases
                .iter()
                .map(|request| {
                    let mut entry = Map::new();
                    entry.insert("name".to_owned(), Value::from(request.name.clone()));
                    if let Some(desc) = &request.desc {
                        entry.insert("desc".to_owned(), Value::from(desc.clone()));
                    }
                    match &request.at {
                        DatabaseAt::Own(file) => {
                            entry.insert("file".to_owned(), Value::from(file.to_string()));
                        }
                        DatabaseAt::Chosen {
                            suggest: Some(suggest),
                        } => {
                            entry.insert("suggest".to_owned(), Value::from(suggest.to_string()));
                        }
                        DatabaseAt::Chosen { suggest: None } => {}
                    }
                    Value::Object(entry)
                })
                .collect();
            out.insert("databases".to_owned(), Value::Array(databases));
        }
        if let Some(tile) = self.tile.as_ref().filter(|_| app) {
            let mut entry = Map::new();
            entry.insert("file".to_owned(), Value::from(tile.file.to_string()));
            entry.insert("line".to_owned(), Value::from(tile.line.clone()));
            entry.insert("count".to_owned(), Value::from(tile.count.clone()));
            let shape = match tile.shape {
                Some(TileShape::Known(shape)) => Some(shape.name),
                _ => None,
            };
            if let Some(shape) = shape {
                entry.insert("shape".to_owned(), Value::from(shape));
            }
            if shape.is_some() || self.drawing.iter().any(|part| part.value.is_some()) {
                entry.insert("values".to_owned(), Value::from(tile.values.clone()));
            }
            out.insert("tile".to_owned(), Value::Object(entry));
        }
        if app && !self.drawing.is_empty() {
            let parts = self.drawing.iter().map(Part::normalized).collect();
            out.insert("drawing".to_owned(), Value::Array(parts));
        }
        if let Some(outbox) = self.outbox.as_ref().filter(|_| app) {
            let mut entry = Map::new();
            entry.insert("folder".to_owned(), Value::from(outbox.folder.to_string()));
            if let Some(receipts) = &outbox.receipts {
                entry.insert("receipts".to_owned(), Value::from(receipts.to_string()));
            }
            out.insert("outbox".to_owned(), Value::Object(entry));
        }
        if let Some(waiting) = self.waiting.as_ref().filter(|_| app) {
            let mut entry = Map::new();
            entry.insert("file".to_owned(), Value::from(waiting.file.to_string()));
            if waiting.window {
                entry.insert("answers".to_owned(), Value::from(ANSWERS_WINDOW));
            }
            out.insert("waiting".to_owned(), Value::Object(entry));
        }
        if let Some(inbox) = self.inbox.as_ref().filter(|_| app) {
            let mut entry = Map::new();
            entry.insert("folder".to_owned(), Value::from(inbox.folder.to_string()));
            entry.insert("ext".to_owned(), Value::from(inbox.ext));
            if let Some(desc) = &inbox.desc {
                entry.insert("desc".to_owned(), Value::from(desc.clone()));
            }
            out.insert("inbox".to_owned(), Value::Object(entry));
        }
        if app && !self.catalog.is_empty() {
            let mut lists = Map::new();
            for request in &self.catalog {
                let mut entry = Map::new();
                if let Some(desc) = &request.desc {
                    entry.insert("desc".to_owned(), Value::from(desc.clone()));
                }
                lists.insert(request.name.to_owned(), Value::Object(entry));
            }
            out.insert("catalog".to_owned(), Value::Object(lists));
        }
        if app && !self.keys.is_empty() {
            let keys = self
                .keys
                .iter()
                .map(|request| {
                    let mut entry = Map::new();
                    entry.insert("name".to_owned(), Value::from(request.name.clone()));
                    entry.insert("host".to_owned(), Value::from(request.host.clone()));
                    if let Some(desc) = &request.desc {
                        entry.insert("desc".to_owned(), Value::from(desc.clone()));
                    }
                    Value::Object(entry)
                })
                .collect();
            out.insert("keys".to_owned(), Value::Array(keys));
        }
        if let Some(sort) = self.sort.filter(|_| !app) {
            out.insert("sort".to_owned(), Value::from(sort.as_str()));
        }
        if let Some(agent) = self.agent.as_ref().filter(|_| !app) {
            out.insert("agent".to_owned(), Value::Object(agent.normalized()));
        }
        Some(out)
    }
}

/// Whether `name` can name a folder, a database, or a key request
/// (`spec/format.md` §3.3):
/// `^[a-z][a-z0-9-]{0,31}$`.
pub(crate) fn is_folder_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= FOLDER_NAME_MAX_BYTES
        && bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `text` is a JSON Pointer (RFC 6901) of at most
/// `POINTER_MAX_CHARS` characters: empty, or tokens that each begin with
/// `/` and escape `~` only as `~0` or `~1`.
fn is_pointer(text: &str) -> bool {
    if text.chars().count() > POINTER_MAX_CHARS {
        return false;
    }
    if text.is_empty() {
        return true;
    }
    let mut chars = text.chars();
    if chars.next() != Some('/') {
        return false;
    }
    while let Some(c) = chars.next() {
        if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return false;
        }
    }
    true
}

/// An array of at most `max` strings of at most `max_chars` characters each.
fn strings(value: &Value, max: usize, max_chars: usize) -> Option<Vec<String>> {
    let items = value.as_array().filter(|items| items.len() <= max)?;
    items
        .iter()
        .map(|item| {
            item.as_str()
                .filter(|text| text.chars().count() <= max_chars)
                .map(str::to_owned)
        })
        .collect()
}

/// Whether a rel relative to an app folder lies in its `data/`, in any
/// spelling a filesystem may treat as the same.
pub(crate) fn in_data(rel: &Rel) -> bool {
    rel.segments()
        .next()
        .is_some_and(|first| fold(first) == fold(DATA))
}

/// `#rgb` or `#rrggbb`, lowercased; anything else is ignored.
fn accent(text: &str) -> Option<String> {
    let hex = text.strip_prefix('#')?;
    let ok = matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then(|| text.to_ascii_lowercase())
}

#[cfg(any(test, fuzzing))]
pub(crate) mod check;
#[cfg(test)]
mod tests;
