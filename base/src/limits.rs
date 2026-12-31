//! Every numeric cap of `spec/limits.md`, as named constants.
//!
//! Code reads limits from here and tests name these constants, never
//! literals. Each limit is declared once, in `limits!` below, which makes its
//! constant, its named cap when it has one, and its entry in `ALL`;
//! `cargo xtask check` holds `ALL` to the table in `spec/limits.md`.

/// One named limit, for code that lists them all (`core.hello`, checks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    /// The name `spec/limits.md` uses.
    pub name: &'static str,
    /// The value: a count, or the unit the name states (bytes, ms, days).
    pub value: u64,
}

impl Limit {
    /// A limit by the name `spec/limits.md` gives it and its value.
    pub const fn new(name: &'static str, value: u64) -> Limit {
        Limit { name, value }
    }
}

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

/// Declares each limit once, after a doc that says what it applies to and
/// what happens when it is exceeded:
///
/// - `"SpecName" CONSTANT = value;` makes the constant, documented under its
///   spec name;
/// - `"SpecName" CONSTANT as CAP = value;` makes `CAP` too, the limit with its
///   name, for a bounded read or a refusal that names the cap (`too_large`'s
///   `cap`, `spec/api.md` §5).
///
/// `ALL` lists every one, in the order written, which is the table's, and
/// `as_usize` holds each as a `usize`.
macro_rules! limits {
    ($($(#[$doc:meta])* $name:literal $constant:ident $(as $cap:ident)? = $value:expr;)*) => {
        $(
            #[doc = concat!("`", $name, "`:")]
            $(#[$doc])*
            pub const $constant: u64 = $value;
            $(
                #[doc = concat!("`", $name, "` with its name, as a cap that is named.")]
                pub const $cap: Limit = Limit::new($name, $constant);
            )?
        )*

        /// Every limit, in the order of `spec/limits.md`.
        pub const ALL: &[Limit] = &[$(Limit::new($name, $constant)),*];

        /// Each limit as a `usize`, for what it bounds in memory: a count of
        /// entries or bytes held. One too large for this target's `usize`
        /// is `usize::MAX`, which holds as much as the target can.
        pub mod as_usize {
            $(
                #[doc = concat!("`", $name, "` as a `usize`.")]
                pub const $constant: usize = super::to_usize(super::$constant);
            )*
        }
    };
}

/// `value` as a `usize`, or `usize::MAX` where it does not fit.
const fn to_usize(value: u64) -> usize {
    if value > usize::MAX as u64 {
        usize::MAX
    } else {
        value as usize
    }
}

limits! {
    /// `file.read`, previews, bridge `arti_read`. When exceeded: `too_large`.
    "ReadMaxBytes" READ_MAX_BYTES as READ = 50 * MIB;

    /// `file.write`, `file.create`, bridge `arti_save`. When exceeded:
    /// `too_large`.
    "WriteMaxBytes" WRITE_MAX_BYTES as WRITE = 10 * MIB;

    /// `arti.json`. When exceeded: manifest ignored with `manifest_too_large`.
    "ManifestMaxBytes" MANIFEST_MAX_BYTES as MANIFEST = MIB;

    /// entries in `schemas`. When exceeded: manifest ignored with
    /// `schemas_too_many`.
    "ManifestMaxSchemas" MANIFEST_MAX_SCHEMAS = 64;

    /// host names in `network`. When exceeded: manifest ignored with
    /// `network_too_many`.
    "NetworkMaxDomains" NETWORK_MAX_DOMAINS = 16;

    /// requests in `folders` (`spec/format.md` §3.3). When exceeded:
    /// manifest ignored with `folders_too_many`.
    "FoldersMax" FOLDERS_MAX = 8;

    /// requests in `keys` (`spec/format.md` §3.9). When exceeded: manifest
    /// ignored with `keys_too_many`.
    "KeysMaxPerApp" KEYS_MAX_PER_APP = 8;

    /// requests in `databases` (`spec/format.md` §3.11). When exceeded:
    /// manifest ignored with `databases_too_many`. Initial value, to revisit
    /// with measurements.
    "DatabasesMax" DATABASES_MAX = 8;

    /// one glob pattern. When exceeded: manifest ignored with
    /// `pattern_too_long`.
    "PatternMaxBytes" PATTERN_MAX_BYTES = 2048;

    /// a portable relative path. When exceeded: `invalid_ref`.
    "RelMaxBytes" REL_MAX_BYTES = 1024;

    /// one path segment. When exceeded: `invalid_ref`.
    "SegmentMaxBytes" SEGMENT_MAX_BYTES = 255;

    /// every walk of a folder tree (`artidir-fs`'s walk) and `artidir
    /// doctor`'s search for temporary files. When exceeded: stop descending;
    /// say so where the result can. Initial value, to revisit with
    /// measurements.
    "ScanMaxDepth" SCAN_MAX_DEPTH = 32;

    /// entries listed by every walk of a folder tree (`artidir-fs`'s walk),
    /// the search index, and `artidir doctor`'s search for temporary files.
    /// When exceeded: stop; say so where the result can. Initial value, to
    /// revisit with measurements.
    "ScanMaxEntries" SCAN_MAX_ENTRIES = 50_000;

    /// `catalog.list` page size. When exceeded: clamp.
    "ListPageMax" LIST_PAGE_MAX = 1000;

    /// `catalog.search`. When exceeded: clamp.
    "SearchResultsMax" SEARCH_RESULTS_MAX = 50;

    /// where no recursive watch keeps the search index fresh (Linux), its age
    /// before the next `catalog.search` rebuilds it. Initial value, to revisit
    /// with measurements.
    "SearchSnapshotMaxAgeSecs" SEARCH_SNAPSHOT_MAX_AGE_SECS = 60;

    /// files scanned by one `catalog.search` with `content`. When exceeded:
    /// stop; `truncated: true`. Initial value, to revisit with measurements.
    "ContentSearchMaxFiles" CONTENT_SEARCH_MAX_FILES = 2000;

    /// bytes read from one file by a content search. When exceeded: skip the
    /// rest of the file.
    "ContentSearchMaxFileBytes" CONTENT_SEARCH_MAX_FILE_BYTES = MIB;

    /// files in one app's `data/` tree. When exceeded: refuse the create with
    /// `too_large`. Initial value, to revisit with measurements.
    "DataMaxFiles" DATA_MAX_FILES as DATA_FILES = 10_000;

    /// folder levels below an app's `data/`. When exceeded: refuse the create
    /// with `too_large`.
    "DataMaxDepth" DATA_MAX_DEPTH as DATA_DEPTH = 8;

    /// active exact-path and directory watches per process. When exceeded:
    /// refuse the subscription with `watch_limit`. Initial value, to revisit
    /// with measurements.
    "WatchMaxPaths" WATCH_MAX_PATHS = 1024;

    /// event coalescing window.
    "WatchCoalesceMs" WATCH_COALESCE_MS = 50;

    /// how long past its close a window waits for the core's writes under
    /// way to the paths it names (`spec/events.md` §3). When exceeded: the
    /// window is sent; a path still being written is `external`.
    "WatchSelfWaitMs" WATCH_SELF_WAIT_MS = 10_000;

    /// how long a write of the core's own that succeeded is recognized in a
    /// window's events, from when it succeeded (`spec/events.md` §3). When
    /// exceeded: the path's change is `external`.
    "WatchSelfRecordMs" WATCH_SELF_RECORD_MS = 10_000;

    /// folder levels the desktop host watches below a folder bound to an
    /// app's request (`spec/bridge.md` §5). When exceeded: a change deeper
    /// is not announced; the guest lists again.
    "BoundWatchMaxDepth" BOUND_WATCH_MAX_DEPTH = 3;

    /// folders the desktop host watches for one bound folder. When
    /// exceeded: further folders are not watched; a change in them is not
    /// announced.
    "BoundWatchMaxFolders" BOUND_WATCH_MAX_FOLDERS = 256;

    /// the statement of one `arti_query` (`spec/bridge.md` §4). When
    /// exceeded: `too_large`. Initial value, to revisit with measurements.
    "QuerySqlMaxBytes" QUERY_SQL_MAX_BYTES as QUERY_SQL = 64 * KIB;

    /// the values of one `arti_query`. When exceeded: `invalid_params`.
    /// Initial value, to revisit with measurements.
    "QueryParamsMax" QUERY_PARAMS_MAX = 100;

    /// rows in one answer of `arti_query`. When exceeded: stop;
    /// `truncated: true`. Initial value, to revisit with measurements.
    "QueryRowsMax" QUERY_ROWS_MAX = 10_000;

    /// one answer of `arti_query`. When exceeded: stop before the row that
    /// would pass it; `truncated: true`. Initial value, to revisit with
    /// measurements.
    "QueryResultMaxBytes" QUERY_RESULT_MAX_BYTES = 8 * MIB;

    /// one statement's run, its wait for the database included. When
    /// exceeded: end it; `unavailable` with `detail: "timed_out"`. Initial
    /// value, to revisit with measurements.
    "QueryMaxMs" QUERY_MAX_MS = 2_000;

    /// the wait for a database its program holds. When exceeded:
    /// `unavailable` with `detail: "locked"`. Initial value, to revisit with
    /// measurements.
    "QueryBusyMs" QUERY_BUSY_MS = 1_000;

    /// how far apart a window sends a guest two changes of one database
    /// (`spec/bridge.md` §5), and how often the core looks at one on macOS
    /// (`spec/events.md` §1). When exceeded: one is sent for all of them.
    /// Initial value, to revisit with measurements.
    "QueryChangedMinMs" QUERY_CHANGED_MIN_MS = 2_000;

    /// watcher restarts before health becomes `failed`.
    "WatchRecoveryAttempts" WATCH_RECOVERY_ATTEMPTS = 3;

    /// one postMessage payload from a guest. When exceeded: drop and reply
    /// `too_large` if it had an id.
    "BridgeMessageMaxBytes" BRIDGE_MESSAGE_MAX_BYTES = 12 * MIB;

    /// outstanding guest requests. When exceeded: `busy`.
    "BridgeInFlightMax" BRIDGE_IN_FLIGHT_MAX = 8;

    /// files named or matched by one `arti_read_many`. When exceeded: clamp;
    /// `truncated: true`.
    "ReadManyMaxFiles" READ_MANY_MAX_FILES = 1000;

    /// content returned by one `arti_read_many` (for `mcp`, `MCPReadMaxBytes`
    /// instead). When exceeded: stop before the file that would pass it and
    /// return a `cursor`; a file larger than the whole budget is reported
    /// `too_large`. Initial value, to revisit with measurements.
    "ReadManyMaxBytes" READ_MANY_MAX_BYTES as READ_MANY = 8 * MIB;

    /// the keys and values one page's web storage holds, counted as their
    /// UTF-8 bytes, as the browsers' 5 MiB (decision 55); and what the core
    /// reads of `data/storage/` when it composes an entry. When exceeded:
    /// `setItem` throws `QuotaExceededError` and changes nothing; the core
    /// stops reading and says the store is truncated.
    "StorageMaxBytes" STORAGE_MAX_BYTES = 5 * MIB;

    /// keys one page's web storage holds, the files one `arti_read_many`
    /// carries. When exceeded: as `StorageMaxBytes`.
    "StorageMaxKeys" STORAGE_MAX_KEYS = 1000;

    /// restarts of the desktop's core helper after unexpected exits. When
    /// exceeded: the shell stops restarting and shows the failure.
    "HelperRestartMax" HELPER_RESTART_MAX = 3;

    /// one guest request in the core helper, timed from when a worker takes
    /// it up. When exceeded: it stops at its next step and is answered
    /// `unavailable` with `detail: "deadline"`. Initial value, to revisit with
    /// measurements.
    "GuestRequestMaxSecs" GUEST_REQUEST_MAX_SECS = 30;

    /// how long a read that brings its file from the cloud waits for it.
    /// When exceeded: `unavailable` with `detail: "not_downloaded"`, and the
    /// system goes on with the download. Initial value, to revisit with
    /// measurements.
    "DownloadWaitSecs" DOWNLOAD_WAIT_SECS = 10;

    /// files the core has the system bring at once, those nobody waits for
    /// any more included: fewer than the workers a guest's requests may
    /// hold, so waits leave one to every other request. When exceeded:
    /// `unavailable` with `detail: "not_downloaded"`, at once. Initial value,
    /// to revisit with measurements.
    "DownloadsMax" DOWNLOADS_MAX = 2;

    /// desktop tabs. When exceeded: older instances are destroyed and
    /// re-created on return. Initial value, to revisit with measurements.
    "GuestInstancesMounted" GUEST_INSTANCES_MOUNTED = 2;

    /// `arti_read` content for the `mcp` principal. When exceeded: `too_large`
    /// with `cap`, `limit`, and `actual`; read part of a JSON file with
    /// `pointer`. Initial value, to revisit with measurements.
    "MCPReadMaxBytes" MCP_READ_MAX_BYTES as MCP_READ = MIB;

    /// MCP `content` text mirror. When exceeded: truncate text;
    /// `structuredContent` keeps the full bounded value. Initial value, to
    /// revisit with measurements.
    "MCPToolResultMaxBytes" MCP_TOOL_RESULT_MAX_BYTES = MIB;

    /// bytes kept in `history/`. When exceeded: drop the oldest bytes; their
    /// activity records stay, marked unavailable. Initial value, to revisit
    /// with measurements.
    "HistoryMaxBytes" HISTORY_MAX_BYTES = 512 * MIB;

    /// age of bytes and activity records kept in `history/`. When exceeded:
    /// drop older bytes and records. Initial value, to revisit with
    /// measurements.
    "HistoryMaxAgeDays" HISTORY_MAX_AGE_DAYS = 30;

    /// versions of one Ref whose records and bytes `history/` keeps. When
    /// exceeded: drop that Ref's older records and the bytes only they name,
    /// before either cap reaches another Ref's. Initial value, to revisit with
    /// measurements.
    "HistoryMaxVersions" HISTORY_MAX_VERSIONS = 100;

    /// activity records kept in `history/`, fewer than a listing holds
    /// (`ScanMaxEntries`). When exceeded: drop the oldest. Initial value, to
    /// revisit with measurements.
    "HistoryMaxRecords" HISTORY_MAX_RECORDS = 40_000;

    /// files of an app's `schemas/` folder whose current version history
    /// holds. When exceeded: the others are not held. Initial value, to
    /// revisit with measurements.
    "HistoryHeldMaxSchemas" HISTORY_HELD_MAX_SCHEMAS = 256;

    /// files one `history.plan` lists and one `history.undo` changes. When
    /// exceeded: the plan lists that many, with `truncated`; the undo is
    /// refused whole with `too_large`. Initial value, to revisit with
    /// measurements.
    "HistoryUndoMaxFiles" HISTORY_UNDO_MAX_FILES as HISTORY_UNDO_FILES = 1_000;

    /// proposals kept for one named agent in `proposals/`. When exceeded: a
    /// new proposal is refused with `too_large`. Initial value, to revisit
    /// with measurements.
    "ProposalsMaxFiles" PROPOSALS_MAX_FILES as PROPOSALS_FILES = 200;

    /// bytes of the proposals kept for one named agent. When exceeded: a
    /// new proposal is refused with `too_large`. Initial value, to revisit
    /// with measurements.
    "ProposalsMaxBytes" PROPOSALS_MAX_BYTES as PROPOSALS_BYTES = 64 * MIB;

    /// how long a proposal is kept. When exceeded: it is dropped. Initial
    /// value, to revisit with measurements.
    "ProposalsMaxAgeDays" PROPOSALS_MAX_AGE_DAYS = 30;

    /// entries kept in `diagnostics/`. When exceeded: drop the oldest.
    "DiagnosticsMaxEntries" DIAGNOSTICS_MAX_ENTRIES = 200;

    /// `notifications/artidir/log` forwarded, `arti_log` recorded. When
    /// exceeded: drop the rest.
    "DiagnosticsRateMax" DIAGNOSTICS_RATE_MAX = 60;

    /// how long the injected reporter in an MCP Apps host waits for the app to
    /// open a session before opening one itself. Initial value, to revisit with
    /// measurements.
    "ReporterConnectMs" REPORTER_CONNECT_MS = 1500;

    /// connections `artidir mcp --http` serves at once. When exceeded: the next
    /// waits to be accepted.
    "MCPHttpConnectionsMax" MCP_HTTP_CONNECTIONS_MAX = 64;

    /// how long a request's head may take to arrive over `artidir mcp --http`,
    /// and how long a connection may wait for its next request. When exceeded:
    /// close the connection. Initial value, to revisit with measurements.
    "MCPHttpHeadReadMs" MCP_HTTP_HEAD_READ_MS = 30_000;

    /// how long a request's body may take to arrive over `artidir mcp --http`.
    /// When exceeded: `408` with `Connection: close`. Initial value, to revisit
    /// with measurements.
    "MCPHttpBodyReadMs" MCP_HTTP_BODY_READ_MS = 30_000;

    /// devices the device listener serves at once, and, counted apart,
    /// connections it reads a hello from at once. When exceeded: a device
    /// past it is refused with `busy` and its connection closes; a
    /// connection past it waits to be accepted. Initial value, to revisit
    /// with measurements.
    "DeviceConnectionsMax" DEVICE_CONNECTIONS_MAX = 4;

    /// how long a connection's first line, its secret, may take to arrive at
    /// the device listener. When exceeded: refuse with `forbidden` and close
    /// the connection. Initial value, to revisit with measurements.
    "DeviceHelloMs" DEVICE_HELLO_MS = 10_000;

    /// a connection's first line at the device listener. When exceeded:
    /// refuse with `forbidden` and close the connection.
    "DeviceHelloMaxBytes" DEVICE_HELLO_MAX_BYTES = KIB;

    /// one line a device sends after its first: `WriteMaxBytes` as base64,
    /// and 1 MiB more. When exceeded: `too_large`, then close the
    /// connection.
    "DeviceLineMaxBytes" DEVICE_LINE_MAX_BYTES as DEVICE_LINE = WRITE_MAX_BYTES.div_ceil(3) * 4 + MIB;

    /// how long a connection to the device listener may go with nothing
    /// from its device, not a byte. When exceeded: close the connection.
    /// Initial value, to revisit with measurements.
    "DeviceIdleSecs" DEVICE_IDLE_SECS = 300;

    /// guest instances open on one connection of the device listener. When
    /// exceeded: `guest.open` answers `busy`. Initial value, to revisit with
    /// measurements.
    "DeviceGuestsMax" DEVICE_GUESTS_MAX = 8;

    /// devices in `devices.json`. When exceeded: adding another is refused
    /// with `too_large`; a file that holds more authenticates no one.
    "DevicesMax" DEVICES_MAX as DEVICES = 8;

    /// one diagnostic message. When exceeded: truncate.
    "DiagnosticMessageMaxBytes" DIAGNOSTIC_MESSAGE_MAX_BYTES = 2 * KIB;

    /// the source one diagnostic names. When exceeded: truncate.
    "DiagnosticSourceMaxBytes" DIAGNOSTIC_SOURCE_MAX_BYTES = 256;

    /// one entry of an app's log, read back from `diagnostics/`. When exceeded:
    /// the entry is not listed.
    "DiagnosticsEntryMaxBytes" DIAGNOSTICS_ENTRY_MAX_BYTES as DIAGNOSTICS_ENTRY = 16 * KIB;

    /// one activity record, read back from `history/`. When exceeded: the
    /// record is not listed.
    "HistoryRecordMaxBytes" HISTORY_RECORD_MAX_BYTES as HISTORY_RECORD = 64 * KIB;

    /// files in one `app.create`. When exceeded: `too_large`.
    "CreateAppMaxFiles" CREATE_APP_MAX_FILES as CREATE_APP_FILES = 32;

    /// total bytes in one `app.create`. When exceeded: `too_large`.
    "CreateAppMaxBytes" CREATE_APP_MAX_BYTES as CREATE_APP_BYTES = 20 * MIB;

    /// `.artidir/preferences.json`. When exceeded: ignore file; use defaults;
    /// advisory `preferences_too_large`.
    "PreferencesMaxBytes" PREFERENCES_MAX_BYTES as PREFERENCES = 256 * KIB;

    /// a settings file read — each in machine state, and the workspace's
    /// `.artidir/preferences.json`. When exceeded: the file is not valid; it
    /// grants and holds nothing, and its revision lets the shell replace it.
    "SettingsMaxBytes" SETTINGS_MAX_BYTES as SETTINGS = MIB;

    /// apps pinned to the rail in `state.json`. When exceeded: `state.set`
    /// refuses with `too_large`.
    "PinsMax" PINS_MAX as PINS = 64;

    /// recents kept in `state.json`. When exceeded: `state.set` refuses with
    /// `too_large`; the shell keeps the newest.
    "RecentsMax" RECENTS_MAX as RECENTS = 20;

    /// apps with the time the user last saw them in `state.json`. When
    /// exceeded: `state.set` refuses with `too_large`; the shell keeps the
    /// newest.
    "SeenMax" SEEN_MAX as SEEN = 256;

    /// days of use kept in `state.json`: five weeks, so four whole ones
    /// whatever day it is. When exceeded: `state.set` refuses with
    /// `too_large`; the shell keeps the newest.
    "DaysMax" DAYS_MAX as DAYS = 35;

    /// Refs one day of use holds in `state.json`. When exceeded: `state.set`
    /// refuses with `too_large`; the shell keeps the first.
    "DayUsedMax" DAY_USED_MAX as DAY_USED = 64;

    /// apps the rail's layout places in `state.json`, in groups or not. When
    /// exceeded: `state.set` refuses with `too_large`; the shell places the
    /// rest after them.
    "LayoutAppsMax" LAYOUT_APPS_MAX as LAYOUT_APPS = 1024;

    /// groups in the rail's layout in `state.json`. When exceeded: `state.set`
    /// refuses with `too_large`.
    "LayoutGroupsMax" LAYOUT_GROUPS_MAX as LAYOUT_GROUPS = 64;

    /// a group's name in the rail's layout. When exceeded: `state.set` refuses
    /// with `too_large`; the shell cuts a longer name at a character boundary.
    "GroupNameMaxBytes" GROUP_NAME_MAX_BYTES as GROUP_NAME = 64;

    /// run records `catalog.agents` reads for one agent, the newest by name.
    /// When exceeded: read no older ones.
    "AgentRunsRead" AGENT_RUNS_READ = 10;

    /// one run record. When exceeded: the record is not valid.
    "AgentRunMaxBytes" AGENT_RUN_MAX_BYTES as AGENT_RUN = 64 * 1024;

    /// the name a writer declares (`by`), as history keeps it. When exceeded:
    /// cut at a character boundary.
    "WriterNameMaxBytes" WRITER_NAME_MAX_BYTES = 64;

    /// the file an app's `tile` names. When exceeded: the tile gives no line
    /// and no count.
    "TileFileMaxBytes" TILE_FILE_MAX_BYTES as TILE_FILE = 64 * 1024;

    /// characters of a tile's line. When exceeded: cut at a character
    /// boundary.
    "TileLineMaxChars" TILE_LINE_MAX_CHARS = 120;

    /// a tile's count. When exceeded: clamp.
    "TileCountMax" TILE_COUNT_MAX = 999_999;

    /// `external_code` issues `check` gives one entry, one for each URL a
    /// script or stylesheet loads. When exceeded: name no more.
    "ExternalCodeMax" EXTERNAL_CODE_MAX = 32;

    /// bytes of the URL an `external_code` issue carries. When exceeded:
    /// cut at a character boundary.
    "ExternalCodeUrlMaxBytes" EXTERNAL_CODE_URL_MAX_BYTES = 1024;

    /// folders `doctor` names in one source whose entry is a link the
    /// core does not follow. When exceeded: name no more, and count the
    /// rest.
    "EntryLinksMax" ENTRY_LINKS_MAX = 32;

    /// the waiting file an app's manifest names, and its receipts, as
    /// `catalog.waiting`, `waiting.answer`, and `waiting.prune` read them.
    /// When exceeded: the waiting file gives its state `too_large` and no
    /// items, and the receipts hold no id.
    "WaitingFileMaxBytes" WAITING_FILE_MAX_BYTES as WAITING_FILE = MIB;

    /// items one `catalog.waiting` gives, across every app. When exceeded:
    /// give no more; `truncated: true`.
    "WaitingListMaxItems" WAITING_LIST_MAX_ITEMS = 500;

    /// the text one `inbox.send` writes, as UTF-8 bytes, and the text a
    /// guest offers. When exceeded: `too_large`, and nothing is written; a
    /// longer offer is no offer.
    "InboxSendMaxBytes" INBOX_SEND_MAX_BYTES as INBOX_SEND = 64 * KIB;
}
