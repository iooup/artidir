# Limits

Every numeric cap lives here. Code MUST read these values from one constants
module (`base/limits`) and tests MUST reference the constants, not literals.
`artidir-keys` reads its own, which are not the core's, from
`keys/src/limits.rs`, in the table of its own below. `cargo xtask
check` holds each module to its table.
Values marked *initial* are starting points to revisit with measurements.

| Name | Value | Applies to | Error when exceeded |
|---|---|---|---|
| `ReadMaxBytes` | 50 MiB (52,428,800) | `file.read`, previews, bridge `arti_read` | `too_large` |
| `WriteMaxBytes` | 10 MiB (10,485,760) | `file.write`, `file.create`, bridge `arti_save` | `too_large` |
| `ManifestMaxBytes` | 1 MiB | `arti.json` | manifest ignored with `manifest_too_large` |
| `ManifestMaxSchemas` | 64 | entries in `schemas` | manifest ignored with `schemas_too_many` |
| `NetworkMaxDomains` | 16 | host names in `network` | manifest ignored with `network_too_many` |
| `FoldersMax` | 8 (*initial*) | requests in `folders` ([`format.md` §3.3](format.md#33-folders)) | manifest ignored with `folders_too_many` |
| `KeysMaxPerApp` | 8 (*initial*) | requests in `keys` ([`format.md` §3.9](format.md#39-keys)) | manifest ignored with `keys_too_many` |
| `DatabasesMax` | 8 (*initial*) | requests in `databases` ([`format.md` §3.11](format.md#311-databases)) | manifest ignored with `databases_too_many` |
| `PatternMaxBytes` | 2,048 | one glob pattern | manifest ignored with `pattern_too_long` |
| `RelMaxBytes` | 1,024 | a portable relative path | `invalid_ref` |
| `SegmentMaxBytes` | 255 | one path segment | `invalid_ref` |
| `ScanMaxDepth` | 32 (*initial*) | every walk of a folder tree: catalog scans; `check` and `arti_check`: the folders checked, the scan of an agent folder, and the scan of an app's `data/`; the newest file below an agent card's fill (`catalog.agents`); the apps at or under the Refs an MCP client's grants name ([`mcp.md` §2](mcp.md#2-grants)); `app.state`; `arti_list` in an app and `arti_read_many`'s glob; `artidir doctor`'s search for temporary files | stop descending; say so where the result can: `truncated`, or `scan_truncated` in `doctor` |
| `ScanMaxEntries` | 50,000 per source (*initial*) | entries listed by every walk of a folder tree: catalog scans and the search index, per source; `check`'s walk of a tree and its scans of an agent folder and of an app's `data/`, the newest file below an agent card's fill, the apps under each Ref an MCP client's grants name, `app.state`, `arti_list` in an app, and `arti_read_many`'s glob, per walk; `artidir doctor`'s search for temporary files, per source and in machine state | stop; say so where the result can: `truncated`, or `scan_truncated` in `doctor` |
| `ListPageMax` | 1,000 | `catalog.list` page size; the proposals one `proposals.list` gives, and the ids one `proposals.accept` or `proposals.reject` takes ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) | clamp; `proposals.list` gives no more, with `truncated: true`, and more ids are `invalid_params` |
| `SearchResultsMax` | 50 | `catalog.search` | clamp |
| `SearchSnapshotMaxAgeSecs` | 60 (*initial*) | the search index's age before the next request that needs it scans the source whole, whatever a watch told of it; where no recursive watch does (Linux, iOS), all that shows it what another program changed | — |
| `ContentSearchMaxFiles` | 2,000 (*initial*) | files scanned by one `catalog.search` with `content`, and by `check`'s scan of an agent folder | stop; `truncated: true` (the scan reports nothing more) |
| `ContentSearchMaxFileBytes` | 1 MiB | bytes read from one file by a content search or `check`'s scan of an agent folder | skip the rest of the file |
| `DataMaxFiles` | 10,000 (*initial*) | files in one app's `data/` tree, counted as a create inside it begins ([`refs-and-storage.md` §5.2](refs-and-storage.md#52-create)) | refuse the create with `too_large` |
| `DataMaxDepth` | 8 | folder levels below an app's `data/` | refuse the create with `too_large` |
| `WatchMaxPaths` | 1,024 (*initial*) | active exact-path and directory watches per process | refuse the subscription with `watch_limit` |
| `WatchCoalesceMs` | 50 | event coalescing window | — |
| `WatchSelfWaitMs` | 10,000 | how long past its close a window waits for the core's writes under way to the paths it names ([`events.md` §3](events.md#3-self-write-echo)) | the window is sent; a path still being written is `external` |
| `WatchSelfRecordMs` | 10,000 | how long a write of the core's own that succeeded is recognized in a window's events, from when it succeeded ([`events.md` §3](events.md#3-self-write-echo)) | the path's change is `external` |
| `BoundWatchMaxDepth` | 3 (*initial*) | folder levels a window watches below a folder bound to an app's request ([`bridge.md` §5](bridge.md#5-artidir-extensions)) | a change deeper is not announced; the guest lists again |
| `BoundWatchMaxFolders` | 256 (*initial*) | folders a window watches for one bound folder | further folders are not watched; a change in them is not announced |
| `QuerySqlMaxBytes` | 64 KiB (*initial*) | the statement of one `arti_query` ([`bridge.md` §4](bridge.md#4-tools)) | `too_large` |
| `QueryParamsMax` | 100 (*initial*) | the values of one `arti_query` | `invalid_params` |
| `QueryRowsMax` | 10,000 (*initial*) | rows in one answer of `arti_query` | stop; `truncated: true` |
| `QueryResultMaxBytes` | 8 MiB (*initial*) | one answer of `arti_query` | stop before the row that would pass it; `truncated: true` |
| `QueryMaxMs` | 2,000 (*initial*) | one statement's run, its wait for the database included | end it; `unavailable` with `detail: "timed_out"` |
| `QueryBusyMs` | 1,000 (*initial*) | the wait for a database its program holds | `unavailable` with `detail: "locked"` |
| `QueryChangedMinMs` | 2,000 (*initial*) | how far apart a window sends a guest two changes of one database ([`bridge.md` §5](bridge.md#5-artidir-extensions)), and how often the core looks at one on macOS ([`events.md` §1](events.md#1-what-is-watched)) | one is sent for all of them |
| `WatchRecoveryAttempts` | 3 | watcher restarts before health becomes `failed` | — |
| `BridgeMessageMaxBytes` | 12 MiB | one postMessage payload from a guest | drop and reply `too_large` if it had an id |
| `BridgeInFlightMax` | 8 per guest instance | outstanding guest requests | `busy` |
| `ReadManyMaxFiles` | 1,000 | files named or matched by one `arti_read_many` | clamp; `truncated: true` |
| `ReadManyMaxBytes` | 8 MiB (*initial*) | content returned by one `arti_read_many` (for `mcp`, `MCPReadMaxBytes` instead) | stop before the file that would pass it and return a `cursor`; a file larger than the whole budget is reported `too_large` |
| `StorageMaxBytes` | 5 MiB (5,242,880) | the keys and values of one page's web storage, as UTF-8 bytes ([`format.md` §3.7](format.md#37-web-storage)), and what the core reads of an app's `data/storage/` to compose its entry | `setItem` throws `QuotaExceededError` and changes nothing; the core stops reading and says the store is truncated |
| `StorageMaxKeys` | 1,000 | keys of one page's web storage, as many as one `arti_read_many` carries | as `StorageMaxBytes` |
| `HelperRestartMax` | 3 | restarts of the desktop's core helper after unexpected exits | the shell stops restarting and shows the failure |
| `GuestRequestMaxSecs` | 30 (*initial*) | one guest request in the core helper, and one request of a device or of its guests on the device listener, timed from when a worker takes it up; on the device listener, also a line written to a device that takes none of it, and the replies a device is owed once its record changes or the listener is turned off, timed from when the listener sees it ([`api.md` §1](api.md#1-transport-neutral-envelope)) | it stops at its next step and is answered `unavailable` with `detail: "deadline"`; a replace, a create, or a delete whose change is made is finished and answered as made ([`refs-and-storage.md` §5](refs-and-storage.md#5-writes)); on the device listener, past the line's or the replies' bound, the connection is cut and what is not written never is |
| `DownloadWaitSecs` | 10 (*initial*) | how long a read that brings its file from the cloud waits for it ([`refs-and-storage.md` §3](refs-and-storage.md#3-secure-resolution)) | `unavailable` with `detail: "not_downloaded"`; the system goes on with the download |
| `DownloadsMax` | 2 (*initial*) | files the core has the system bring at once, those nobody waits for any more included: fewer than the helper's workers, so a wait never holds up the rest | `unavailable` with `detail: "not_downloaded"`, at once |
| `GuestInstancesMounted` | 2 kept alive plus the visible one (*initial*) | desktop tabs, in each window | older clean instances are destroyed and re-created on return |
| `MCPReadMaxBytes` | 1 MiB (*initial*) | `arti_read` content, and a conflict's current content, for the `mcp` principal; the key files `app.entry` composes into an entry ([`format.md` §3.7](format.md#37-web-storage)) | `too_large` with `cap`, `limit`, and `actual`; read part of a JSON file with `pointer`. A conflict leaves the content out |
| `MCPToolResultMaxBytes` | 1 MiB of text content (*initial*) | MCP `content` text mirror | truncate text; `structuredContent` keeps the full bounded value |
| `HistoryMaxBytes` | 512 MiB (*initial*) | bytes kept in `history/` | drop the oldest bytes; their activity records stay, marked unavailable |
| `HistoryMaxAgeDays` | 30 (*initial*) | age of bytes, since they were last kept, and of activity records kept in `history/` | drop older bytes and records |
| `HistoryMaxVersions` | 100 (*initial*) | versions of one Ref whose records and bytes `history/` keeps | drop that Ref's older records and the bytes only they name, before `HistoryMaxRecords` or `HistoryMaxBytes` reaches any other Ref's |
| `HistoryMaxRecords` | 40,000 (*initial*) | activity records kept in `history/`, fewer than `ScanMaxEntries`, so a listing of them is whole | drop the oldest records |
| `HistoryHeldMaxSchemas` | 256 (*initial*) | files of an app's `schemas/` folder whose current version `history/` holds | the others are not held |
| `HistoryRecordMaxBytes` | 64 KiB | one activity record, read back from `history/` | the record is not listed |
| `HistoryUndoMaxFiles` | 1,000 (*initial*) | files one `history.plan` lists and one `history.undo` changes | `history.plan` lists that many, with `truncated`; `history.undo` is refused whole with `too_large`, and changes nothing |
| `ProposalsMaxFiles` | 200 per named agent (*initial*) | proposals kept for one agent in `proposals/` ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) | refuse a new proposal with `too_large` |
| `ProposalsMaxBytes` | 64 MiB per named agent (*initial*) | bytes of the proposals kept for one agent | refuse a new proposal with `too_large` |
| `ProposalsMaxAgeDays` | 30 (*initial*) | age of a proposal kept in `proposals/` | drop it |
| `DiagnosticsMaxEntries` | 200 per app | entries kept in `diagnostics/` | drop the oldest |
| `DiagnosticsEntryMaxBytes` | 16 KiB | one entry of an app's log, read back from `diagnostics/` | the entry is not listed |
| `DiagnosticsRateMax` | 60 per minute per guest instance, or per app in each MCP host process | `notifications/artidir/log` forwarded, `arti_log` recorded | drop the rest |
| `ReporterConnectMs` | 1,500 (*initial*) | how long the injected reporter in an MCP Apps host waits for the app to open a session before opening one itself | — |
| `MCPHttpConnectionsMax` | 64 | connections `artidir mcp --http` serves at once | the next waits to be accepted |
| `MCPHttpHeadReadMs` | 30,000 (*initial*) | how long a request's head may take to arrive over `artidir mcp --http`, and how long a connection may wait for its next request | close the connection |
| `MCPHttpBodyReadMs` | 30,000 (*initial*) | how long a request's body may take to arrive over `artidir mcp --http` | `408` with `Connection: close` |
| `DeviceConnectionsMax` | 4 (*initial*) | devices the device listener serves at once, and, counted apart, connections it reads a hello from at once ([`api.md` §1](api.md#1-transport-neutral-envelope)) | a device past it is refused with `busy` and its connection closes; a connection past it waits to be accepted |
| `DeviceHelloMs` | 10,000 (*initial*) | how long a connection's first line, its secret, may take to arrive at the device listener | refuse with `forbidden` and close the connection |
| `DeviceHelloMaxBytes` | 1 KiB | a connection's first line at the device listener | refuse with `forbidden` and close the connection |
| `DeviceLineMaxBytes` | 15,029,592 (`WriteMaxBytes` as base64, and 1 MiB more) | one line a device sends after its first | `too_large`, then close the connection |
| `DeviceIdleSecs` | 300 (*initial*) | how long a connection to the device listener may go with nothing from its device, not a byte | close the connection |
| `DeviceGuestsMax` | 8 (*initial*) | guest instances open on one connection of the device listener | `guest.open` answers `busy` |
| `DevicesMax` | 8 | devices in `devices.json` ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)) | adding another is refused with `too_large`; a file that holds more authenticates no one |
| `DiagnosticMessageMaxBytes` | 2 KiB | one diagnostic message | truncate at a character boundary; never refuse the report |
| `DiagnosticSourceMaxBytes` | 256 | the source one diagnostic names | truncate at a character boundary |
| `CreateAppMaxFiles` | 32 | files in one `app.create` | `too_large` |
| `CreateAppMaxBytes` | 20 MiB | total bytes in one `app.create` | `too_large` |
| `PreferencesMaxBytes` | 256 KiB | `.artidir/preferences.json` | ignore file; use defaults; advisory `preferences_too_large` |
| `SettingsMaxBytes` | 1 MiB | a settings file read, by any reader: each in machine state ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)) and `.artidir/preferences.json`; and the marker of the skill where agents read it, as `doctor` and the desktop app read it ([`cli.md` §4](cli.md#4-distribution)) | the file is not valid: it grants and holds nothing, and its revision lets the shell replace it; a marker past it cannot be read, so its skill is stale |
| `PinsMax` | 64 | apps pinned to the rail in `state.json` | `state.set` refuses with `too_large` |
| `RecentsMax` | 20 | recents kept in `state.json` | `state.set` refuses with `too_large`; the shell keeps the newest |
| `SeenMax` | 256 | apps with the time the user last saw them in `state.json` | `state.set` refuses with `too_large`; the shell keeps the newest |
| `DaysMax` | 35 | days of use kept in `state.json`: five weeks, so four whole ones whatever day it is | `state.set` refuses with `too_large`; the shell keeps the newest |
| `DayUsedMax` | 64 | Refs one day of use holds in `state.json` | `state.set` refuses with `too_large`; the shell keeps the first |
| `LayoutAppsMax` | 1,024 | apps the rail's layout places in `state.json`, in groups or not | `state.set` refuses with `too_large`; the shell places the rest after them |
| `LayoutGroupsMax` | 64 | groups in the rail's layout in `state.json` | `state.set` refuses with `too_large` |
| `GroupNameMaxBytes` | 64 | a group's name in the rail's layout | `state.set` refuses with `too_large`; the shell cuts a longer name at a character boundary |
| `AgentRunsRead` | 10 | run records `catalog.agents` reads for one agent, the newest by name | read no older ones |
| `AgentRunMaxBytes` | 64 KiB | one run record | the record is not valid |
| `WriterNameMaxBytes` | 64 | the name a writer declares (`by`), as history keeps it ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) | cut at a character boundary |
| `TileFileMaxBytes` | 64 KiB | the file an app's `tile` names ([`format.md` §3.4](format.md#34-the-tile)) | the tile gives no line and no count |
| `TileLineMaxChars` | 120 (*initial*) | characters of a tile's line | cut at a character boundary |
| `TileCountMax` | 999,999 | a tile's count | clamp |
| `ExternalCodeMax` | 32 | `external_code` issues `check` gives one entry, one for each URL a script or stylesheet loads ([`format.md` §7](format.md#7-validation)) | name no more |
| `ExternalCodeUrlMaxBytes` | 1,024 | bytes of the URL an `external_code` issue carries | cut at a character boundary |
| `EntryLinksMax` | 32 | folders `doctor` names in one source whose entry is a link the core does not follow ([`cli.md` §2.1](cli.md#21-the-doctor-report)) | name no more; `entryLinksMore` counts the rest |
| `WaitingFileMaxBytes` | 1 MiB (*initial*) | the waiting file an app's manifest names, and its receipts, as `catalog.waiting`, `waiting.answer`, and `waiting.prune` read them, and each answer `waiting.prune` reads before it removes it ([`api.md` §3](api.md#3-methods)) | the waiting file gives its state `too_large` and no items; the receipts hold no id; a larger answer stays |
| `WaitingListMaxItems` | 500 (*initial*) | items one `catalog.waiting` gives, across every app | give no more; `truncated: true` |
| `InboxSendMaxBytes` | 64 KiB (65,536) (*initial*) | the text one `inbox.send` writes, as UTF-8 bytes ([`api.md` §3](api.md#3-methods)), and the text a guest offers ([`bridge.md` §5](bridge.md#5-artidir-extensions)) | `too_large`, and nothing is written; a longer offer is no offer |

## artidir-keys

The bounds of one `artidir-keys send`
([`keys/README.md`](../keys/README.md) owns the command).

| Name | Value | Applies to | Error when exceeded |
|---|---|---|---|
| `KeysRequestMaxBytes` | 1 MiB (1,048,576) (*initial*) | the body one `send` reads on standard input | nothing is sent; exit 1 with `body_too_large` |
| `KeysResponseMaxBytes` | 4 MiB (4,194,304) (*initial*) | the body of the answer | `curl`'s group is ended and nothing of the answer is passed on; exit 3 with `too_large` |
| `KeysSendMaxSeconds` | 30 (*initial*) | the time the body may take to arrive, and the time `curl` may take | nothing is sent, or `curl`'s group is ended; exit 1 with `body_timed_out`, or exit 3 with `timed_out` |
