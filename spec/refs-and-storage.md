# Refs and storage

This file owns sources, Refs, secure resolution, reads, revisions, writes,
preferences, and machine state. Caps are in [`limits.md`](limits.md).

## 1. Sources

A **source** is a mounted root directory.

| Field | Rule |
|---|---|
| `id` | `^[a-z0-9][a-z0-9-]{0,31}$`. `main` is reserved for the workspace. |
| `root` | Absolute native path. Machine-local; never sent over the API, CLI reports, or MCP. |
| `kind` | `main` or `mounted` |
| `available` | `false` when the root cannot be opened, or overlaps machine state or an earlier source (below); the source stays listed |

- `main` is the workspace: `~/ArtidirSpace`, unless the user chose
  another folder at first launch or later in Settings — iCloud Drive,
  Dropbox, or a git checkout all work. The
  `shell` principal sets it through `source.setMain` after a native folder
  picker. Until a folder is chosen, `source.list` says so
  (`workspaceChosen: false`) and the desktop shell asks where the workspace
  lives; `source.setMain` without a path chooses the default folder and
  makes it if it is absent. The workspace cannot be removed.
  Choosing another folder moves nothing: the old folder stays as it was,
  guests open in `main` close after the dirty-state guard, and history made
  under the old root is never restored into the new one (§8). Machine-local
  records keyed by `main:` Refs — the apps and folders in `agents.json`,
  network consents, bound folders and databases, pins, recents, when each app was seen,
  and places in the rail's layout — would otherwise follow their paths
  into the new folder, so `source.setMain` removes them after the shell shows
  what will be cleared; the user grants again in the new folder. So does
  every write a device was given by name in `main` in `devices.json`: its
  apps, and its documents there, which were given in the old folder. A
  device given everything keeps that, and holds the new folder. Documents
  it was given in a mounted source stay, and give nothing while that
  source touches the new folder
  ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)). A bound
  folder is keyed by two Refs, the app's and the folder's, and goes when
  either is a `main:` Ref. A list given to an app in `main` goes with
  its app's record; one given to an app in a mounted folder stays, and
  gives nothing while `main` is another folder than the one it was given
  for ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)). When `agents.json`, `consents.json`, or
  `devices.json` does not parse, its records cannot be cleared, and
  `source.setMain` to another folder is refused (`unsupported`) before
  anything changes. A device's writes are taken away before the folder
  changes, so no device is minted from a record that names the new
  folder's files; a change that then fails leaves them taken away. Choosing
  the folder already in use clears nothing. Every artidir process
  checks `sources.json` before each request, as `artidir mcp` checks
  `agents.json` ([`mcp.md` §2](mcp.md#2-grants)). One request at a
  time reads a changed file and opens the sources it names; a request
  that comes meanwhile goes on with the table as it is, so a source's
  folder that does not answer holds up only the request that opens it.
  The request that changes the file answers with the table it then
  describes. A request stopped while it reads the file, or opens the
  sources it names, changes nothing: the table stays as it was, and the
  next request reads the file again.
- A synced workspace keeps its sync tool's behavior: conflict copies such as
  `board 2.json` appear as ordinary files, and placeholders not yet
  downloaded are `unavailable` (§3).
- Other sources are added only through `source.mount` by the `shell`
  principal after a native folder picker. The id is derived from the folder
  name: lowercased, each run of characters outside `[a-z0-9]` replaced by one
  `-`, no `-` at either end, cut to 32 bytes, and `folder` when nothing is
  left; a taken id — `main` always is — gets the first free suffix `-2`,
  `-3`, …, with the name cut so the id stays within 32 bytes. A folder that
  is already a source, by whatever path reaches it, keeps its id. `source.unmount` removes a mounted
  source and, as `source.setMain` does for `main:`, the records keyed by its
  Refs — a bound folder inside it too, whichever source its app is in — so
  a folder mounted later under the same id inherits none of them. A device
  that was given the source, to read or to write documents in, loses it
  first: `source.unmount` takes it from
  every device's record in `devices.json` before the source goes, and is
  refused before anything changes when that file cannot be read or
  written; one that does not parse authenticates no one, gives nothing,
  and is left as it is. `source.mount` clears an id it just took from any
  device's record that still names it, and does not mount the folder when
  it cannot
  ([decision 40](../docs/decisions.md#40-devices)).
- No two sources of a table overlap, and no source overlaps machine
  state: no source's folder is, is inside, or is around another's, or
  machine state's folder (§6), so one file has one Ref, under one set of
  grants, consents, records, history, and watches, and no Ref reaches
  machine state
  ([decision 57](../docs/decisions.md#57-sources-never-overlap)).
  Before anything is written or cleared, `source.mount` and
  `source.setMain` refuse a folder that is, lies inside, or holds machine
  state's — `forbidden`, `detail` `machine_state`, naming no path — and
  `source.mount` a folder that lies inside a source's folder or holds
  one, `source.setMain` one that is, lies inside, or holds a mounted
  source's: `forbidden`, `detail` `overlap`, the ids of the sources it
  overlaps — the one it lies in, or the ones it holds — and, where it
  lies in an available one and a Ref names it there, the Ref it is
  reached at already. Where it cannot be told whether the folder overlaps
  a source or machine state (below), both refuse it: `detail`
  `overlap_unknown`, with the ids of those sources, and `machineState`
  where machine state is among them ([`api.md` §3](api.md#3-methods)).
  Every source whose folder opens is judged, one listed not available
  too, and the workspace `source.setMain` replaces is not; a source whose
  folder did not open when the table was built is judged where it opens
  now, a table built first, which may take a source away and end its
  guests as any table does, and one that does not open is not judged.
  Without a path, `source.setMain` judges the default folder before it
  makes it, by the nearest folder above it that exists. A mount that has
  written `sources.json` is not stopped before it answers, as a write is
  not (§5); it is taken back out of the file and refused where the table
  built after it lists it not available, or does not hold it, or where,
  judged again as it was judged, by the folder that table opened at its
  path, read where it lies now, against machine state and the sources
  before it in the file, it would not have been mounted, as the later of
  two mounts judged at once may be.
- Overlap is found by the folders held open, never by the path the user
  typed: two folders are one where their device and inode are; one lies
  inside another where the other's device and inode are among the
  folders above it, read by `..` from the open folder; where the path the
  system keeps for it lies below the other's; or where the trailing names
  of that path, from the longest down to the last, opened inside the
  other's folder, each a folder and none a link, reach its device and
  inode. On macOS the path the system gives with no firmlink in it
  (`F_GETPATH_NOFIRMLINK`), and the path it keeps joined below the
  folder its volume is mounted at, are paths to the folder too, for the
  second route and the third. A link, another spelling of a name on a volume
  that does not tell spellings apart, a folder moved since it opened, a
  folder macOS names by a firmlink (`/Users`, which lies in
  `/System/Volumes/Data`, in `/System/Volumes`, and in `/System`), and a
  volume mounted in such a folder (`/Volumes/X`) are all found. It
  cannot be told where the walk by `..` stops before the top and the
  system keeps no path; on macOS, where a folder is on a volume not
  mounted at `/`, or one the system does not name, the system gives no
  path for it with no firmlink in it, and the path it keeps starts at
  that volume's folder, as a volume's mounted in a firmlinked folder
  does; on iOS, where the system keeps no path for a folder, wherever the
  walk by `..` stops; where a step of the names cannot be read now; or
  where a path to it is more than 256 names deep, the one with no firmlink
  in it counted too. A table reads where a
  folder lies once, when it opens the folder, and nothing of an
  available source's folder it keeps, while a source listed not
  available is opened by its path again at each table; a mount and
  `source.setMain` read where each folder lies again.
- A table read from `sources.json` lists a source whose folder is, is
  inside, or is around machine state not available, with `machineState`;
  then it keeps, in the file's order and `main` first, each source whose
  folder overlaps no earlier available source's, what cannot be told
  counting as apart. A later one stays listed, not available, with
  `overlaps` naming the earlier one, said only to a caller that
  `source.list` shows that one to. The Refs of a source not available for
  either reason reach nothing, and its guests, and what guests and
  devices elsewhere held in it, end as when a source goes; a device has
  it again when it next connects after it is available. Nothing recorded
  for it is cleared: once the user unmounts the other, or moves the
  folder, it is available with what they gave it. Every process that
  opens both folders keeps the same source. A source whose folder does
  not open is judged by the table that opens it, in the file's order,
  `main` too: until then the one that opened is available and the other
  is not, and then the earlier takes its place. A table is built at a
  change of `sources.json`, at a process's start, and when
  `source.mount` or `source.setMain` finds such a folder open; a process
  whose table was built while the earlier source's folder did not open
  keeps the later until its next table, while a process that starts
  after the folder opens keeps the earlier, and one file has a Ref in
  each until then. Not reached:
  - a folder the user moves on disk into another source's, or into machine
    state, after a table opened it, which that process reaches under both
    until it opens the source again, while a process that starts opens the
    source at the folder it was mounted at;
  - a source the system names by a path of its own, as a bind mount on
    Linux or a FUSE or bindfs loopback of a folder that lies in another
    source, or a network share mounted at two places;
  - a source a table keeps where its place cannot be told;
  - two processes whose tables were built on either side of a folder's
    opening, as above, or that take different workspace folders where
    `sources.json` names none, or different machine state; and
  - a process given sources of its own, judged against its own and its
    machine state alone, apart from machine state's table.
- The CLI and the MCP host receive sources as explicit arguments
  (`--source id=path`) or from the desktop host's machine state read-only; they
  never mount on their own. Given sources whose folders overlap refuse
  the process at start, naming the two, and so does a given source whose
  folder is, is inside, or is around the process's machine state, naming
  the source and machine state, never a path, and so does a given source
  whose place against machine state or an earlier given source cannot be
  told, as a mount of it is refused, and so does the default workspace
  folder the process is given, where `sources.json` names none or names
  that folder by the same path, and it is, is inside, or is around
  machine state; a given
  source whose folder does not open at start is not judged, and stays
  unavailable.

## 2. Refs

A **Ref** identifies an artifact: `<sourceId>:<rel>`, where `<rel>` follows
[`format.md` §5](format.md#5-portable-relative-paths). The source root is
`<sourceId>:.`.

- Parsing MUST reject absolute paths, `..`, backslashes, control characters,
  and empty segments with `invalid_ref`, and a request for a Ref in a source
  that is not configured MUST get `invalid_ref` too. `state.json` and
  `agents.json` keep such a Ref, which reaches nothing until its source is
  back ([`api.md` §3](api.md#3-methods), [`mcp.md` §2](mcp.md#2-grants)).
- Refs compare byte-for-byte. The canonical Ref is produced only by `base/ref`;
  no other package builds Refs by string concatenation.
- Display names are separate from Refs and never used for identity.

## 3. Secure resolution

All filesystem access goes through `core/fsroot`, the `artidir-fs` crate
under the core's name, built on `cap-std`: each
source root is a `Dir` capability that resolves paths without escaping it
and exposes its descriptor for the system calls below.

- A path is resolved component by component inside the root. A symlink is
  followed only if its target stays inside the same root; otherwise the entry
  is reported as `forbidden` and is not readable, writable, or listable as a
  directory. An absolute symlink is never followed, even when its target lies
  inside the root, because the root's native path is machine-local and moves
  with the workspace; a symlink loop is `forbidden` too.
- For every object it opens, `core/fsroot` reports the **resolved Ref**: the
  Ref of the object actually held open, after in-root symlinks. Authority is
  checked against the requested Ref and the resolved Ref
  ([`capabilities.md` §2](capabilities.md#2-check)); a symlink therefore
  never reaches a file its caller could not name directly. The resolved Ref
  comes from the path the system keeps for the open descriptor (`F_GETPATH`
  on macOS, `/proc/self/fd` on Linux) and must name the same device and inode
  when looked up again. When it does not because another writer replaced or
  moved the object since it was opened — as every atomic save does — the
  core opens it again, a bounded number of times. A path outside the root,
  hidden, or not a valid Ref, or an object that keeps changing, is
  `forbidden`. On a filesystem that ignores case or normalization, the
  resolved Ref carries the name as stored.
- A file read in a folder the core holds open — a folder a walk of a tree
  listed, for `app.state`, or the folder of the files `arti_read_many`
  reads — is opened by its name in that folder, never through a symlink,
  so no folder above it is resolved again. Its resolved Ref still comes
  from the path the system keeps for its descriptor, which must be the
  folder's resolved Ref and the name as stored; the name looked up again
  in that folder must name the same device and inode. A name that is a
  symlink, is gone, or is spelled other than as stored, and a file or
  folder that another writer replaced or moved, are resolved from the
  root as above, so the read answers what a read from the root answers.
- Only regular files are read. FIFOs, sockets, and devices are `unsupported`.
- Hidden entries (a segment starting with `.`) are not listed and cannot be
  addressed by guests or MCP. Nor are entries whose names cannot form a Ref
  (not UTF-8, or breaking [`format.md` §5](format.md#5-portable-relative-paths)). The `shell` principal reads
  `.artidir/preferences.json` through `prefs.*`, not through `file.*`.
- Case sensitivity and Unicode normalization follow the filesystem. The core
  never folds a Ref it stores or returns. Denies, however, match every
  spelling a filesystem may treat as the same name
  ([`capabilities.md` §2](capabilities.md#2-check)), because APFS ignores
  case and normalization when it looks a name up.
- A file whose content is not present locally — for example an iCloud Drive
  placeholder that has not been downloaded — is not read, because reading
  it blocks until the download ends. The core returns `unavailable` with
  `detail: "not_downloaded"`. On macOS the core also turns off the
  materialization of dataless files for its own threads, so an access that
  would download fails instead of blocking.
- **The one file a person opened is brought.** Where the core's host allows
  it, as the desktop's helper and the device listener on macOS do and no
  other host does,
  `file.read` with `download` and an `arti_read` have the system download
  such a file, then read it. The core first judges the read as any other,
  on the file's resolved Ref and its size, so a file the caller may not
  read, or one past `ReadMaxBytes`, is never asked for. The system is asked
  on a thread of its own; the read waits at most `DownloadWaitSecs`, and
  then answers `not_downloaded` as above while the download goes on; the
  file's arrival is a change like another
  ([`events.md`](events.md)). At most `DownloadsMax` are under way. What
  looks at many files, or at one nobody opened — a listing, a search, a
  thumbnail, `arti_read_many`, a watch — never brings one
  ([decision 15](../docs/decisions.md#15-file-identity)).

## 4. Reads and revisions

`file.read` returns the exact bytes (up to `ReadMaxBytes`) and a **revision**:

```text
revision = "sha256:" + lowercase hex SHA-256 of the exact bytes returned
```

- The revision is computed from the same bytes returned in that response,
  never from metadata and never from a cache that could disagree.
- A listing that names a file's revision without its content —
  `app.state`'s InitialState, `catalog.agents` — may name the revision the
  core computed before, and for a `.json` file in an app's `data/` the
  state it judged, of the same file unchanged: the same resolved Ref,
  device and inode, size, and modification time, and for a state the same
  manifests of the apps whose `data/` holds the file and the same bytes of
  every schema document their mapped schemas read. Metadata only says when
  an earlier digest of the bytes still stands; a file whose modification
  time is unknown is read each time, and what the core keeps is its own,
  bounded, and gone when it stops. A write that leaves a file its inode,
  size, and modification time — in place, with the time set back or
  within the time's granularity — is not seen by such a listing until one
  of them changes. A read returns the revision of the bytes, and a replace
  based on the revision the listing named is a conflict (§5.1).
- Revisions are safe to expose to guests, CLI reports, and MCP clients. They
  reveal nothing a reader does not already hold.
- Text is returned as UTF-8 when the bytes are valid UTF-8 and the caller did
  not ask for `base64`; otherwise as base64. A `.json` file in an app's
  `data/` is always UTF-8 JSON without a byte order mark.

## 5. Writes

A write or delete through an in-root symlink acts on the file the symlink
reaches — its resolved Ref, which authority also checks (§3) — and the
symlink stays. Once the parent directory is locked, every step works on
names inside that open directory and never resolves a path again.

A request that is stopped — its deadline passed
([`limits.md`](limits.md), `GuestRequestMaxSecs`) or its caller cancelled
it — stops a replace, a create, or a delete before the rename or the
unlink that makes its change, or not at all. Stopped before it, the write
has changed no file; a create in an app's `data/` may have made folders
it needed (§5.2), which stay. Once the change is made, the flush and the
history record (§8) follow whatever the request's deadline says, and the
write is answered as made.

### 5.1 Replace

`file.write {ref, content, baseRevision}` replaces an existing file:

1. `policy.Check(cap, write, ref)`.
2. Enforce `WriteMaxBytes`, and, for a `.json` file in an app's `data/`,
   JSON validity, the mapped schema, and the shape the app's manifest
   names for the file
   ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)).
   The check runs for every principal,
   on the Ref asked for and on the Ref it resolves to, for every app whose
   `data/` holds the file (an app nested in another's `data/` follows both
   apps' rules); `.json` and `data` compare in any spelling a filesystem may
   treat as the same. A `.json` file whose mapped schema is unavailable, or
   in the `data/` of an app whose manifest is ignored, is read-only: a
   write or delete of it is `forbidden`
   ([`format.md` §7–8](format.md#8-data-schemas)). A write of a path in
   an app's outbox folder that is no outbox file is `forbidden` the same
   way, and for the `mcp` and `cli` principals alone so is a write or
   delete of a file named as an answer in the outbox of an app that says
   only a window answers it
   ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)).
3. Acquire the lock of the target's **parent directory**: an in-process lock
   keyed by the directory's (device, inode), plus `flock` on an open
   descriptor of that directory. Two Refs that reach the same file — through
   different sources or different spellings — serialize together, and so do
   the desktop's core helper, the CLI, and the MCP host.
4. Read the current bytes (bounded) and compute their digest. If it differs
   from `baseRevision`, release and return `conflict` with the current
   revision (and the current content when it is within `WriteMaxBytes`).
5. Write a temporary file in the same directory named
   `.artidir-tmp-<16 random hex>`, with the original file's mode, and order
   its data before the rename: `fsync` on Linux; on macOS
   `fcntl(F_BARRIERFSYNC)` is enough here, because a full flush follows.
6. Record the current bytes in history (§8; history needs no flush of its
   own), record for the watch the revision the write will leave
   ([`events.md` §3](events.md#3-self-write-echo)), then `rename` the
   temporary file over the target and **flush the directory durably**:
   `fsync` on Linux, `fcntl(F_FULLFSYNC)` on macOS, which flushes the
   drive's cache (plain `fsync` does not). The write is durable only now.
7. Settle the watch's record, and return the new revision, computed from
   the bytes written. A write that fails or is stopped once it is recorded
   for the watch withdraws the record.

This is **bounded optimistic concurrency**. A writer that is not artidir and
changes the file between step 4 and step 6 can be overwritten; the window is
the duration of one small write. This limit is documented, not hidden, and
the watcher will report the later change as an ordinary invalidation.

### 5.2 Create

`file.create {ref, content}` creates a file that MUST NOT exist:

- Hold the parent directory's lock as in §5.1 step 3.
- Write a temporary file as above, record it for the watch as in §5.1
  step 6, then publish it with an atomic rename that refuses to replace —
  `renamex_np(RENAME_EXCL)` on macOS, `renameat2(RENAME_NOREPLACE)` on
  Linux — and flush the directory and settle the record as in §5.1 steps
  6 and 7. If neither rename is available, return `unsupported` rather
  than fall back to a racy check.
- If the target exists, return `exists` and remove the temporary file.
- Parent directories are not created implicitly, with two exceptions.
  `scaffold`, seeding, and app creation publish a whole new directory tree
  through a no-replace rename of a staged directory; `app.create` also
  makes the one folder that holds it when absent, inside a folder that
  exists. A create inside an app's
  `data/` creates the missing folders between `data/` (included) and the
  file, down to `DataMaxDepth`, each with a no-clobber `mkdir` after
  authority accepts that folder's resolved Ref.
- A create inside an app's `data/` — `history.restore` of a file that is
  gone among them (§8) — is refused with `too_large` when that `data/`
  tree already holds `DataMaxFiles` files ([`limits.md`](limits.md)):
  the regular files a listing shows, none through a symlink. The count is
  taken before the create, outside the lock, so creates at the same moment
  may each pass it once; a replace or a delete is never refused by it.
- A created file has mode `0644`; a replaced file keeps its mode.

### 5.3 Never

- No multi-file transaction, batch write, or rename API is exposed.
- No `guest` write ever lands outside its app's `data/`, except in a folder
  the user let the app write in, and no `mcp` write outside the `data/` of
  an app it may edit, the non-data files of an app it may change, a
  create-only folder, or a new app folder
  ([`capabilities.md` §3–4](capabilities.md#4-app-contracts)). Protected
  names are compared folded ([`capabilities.md` §2](capabilities.md#2-check)).
- Temporary files that survive a crash are never deleted automatically:
  deleting by name after a check is a race. `artidir doctor` lists them
  ([`cli.md` §2.1](cli.md#21-the-doctor-report)).

### 5.4 JSON values from tools

`file.write` and `file.create` write `content` byte for byte. When a tool
writes a JSON value (`arti_save`'s `data`), the core writes that value's exact
JSON text as received, re-indented with two spaces and ended with one
newline. Only whitespace changes: key order, number literals, and string
escapes are preserved, so large integers keep their digits and diffs stay
readable. The core never decodes the value into a map and encodes it again.

### 5.5 Delete

`file.delete {ref, baseRevision}` removes one file
([decision 20](../docs/decisions.md#20-agent-workflow)):

1. `policy.Check(cap, delete, ref)`.
2. Hold the parent directory's lock as in §5.1 step 3.
3. Read the current bytes and compare their digest with `baseRevision`; on a
   mismatch return `conflict` with the current revision.
4. Record the bytes in history (§8), record the path's absence for the
   watch, then `unlink` the file and flush the directory as in §5.1 steps
   6 and 7.

Only regular files are deleted, never folders; a folder left empty stays.
Deleted bytes are recoverable only while history keeps them.

## 6. Preferences and machine state

| File | Location | Content | Portable |
|---|---|---|---|
| `preferences.json` | `.artidir/` in the workspace; while no workspace folder is configured, machine state's folder (below) | `{ "version": 1, "theme", "accent", "density", "markdownSize", "ground" }` | Yes, in the workspace; no, in machine state |
| `sources.json` | platform config dir (`~/Library/Application Support/artidir/` on macOS, `$XDG_CONFIG_HOME/artidir/` on Linux) | `{ "version": 1, "main"?, "sources": [{ "id", "root" }] }`: the workspace folder when the user chose one (§1), and the mounted sources | No |
| `state.json` | same | `{ "version": 1, "pins"?, "recents"?, "seen"?, "days"?, "layout"? }`: the apps pinned to the rail in rail order (at most `PinsMax`) and the artifacts opened, newest first (at most `RecentsMax`), as Refs; when the user last saw each app, `[{ "ref", "at" }]` with an RFC 3339 time, newest first (at most `SeenMax`); what the user used on each day, `[{ "day", "used" }]`, newest first (at most `DaysMax` days, each with at most `DayUsedMax` Refs); and the rail as the user arranged it, in order, each entry an app, `{ "ref" }`, or a group of apps, `{ "group", "apps" }`, with its name and its apps' Refs (at most `LayoutGroupsMax` groups and `LayoutAppsMax` apps in all), which arranges the rail and moves nothing on disk; written through `state.set` with a base revision. Window frames stay with the system's window restoration | No |
| `seeds.json` | same | `{ "version": 1, "workspaces": [{ "root", "seeded" }] }`: for each workspace folder, the shipped examples seeded there, still listed after the user removes them (§7) | No |
| `consents.json` | same | consent records, one per app Ref: the identity of the app's folder they were given to, `folder: { "inode", "born": { "secs", "nanos" } }`, its inode and its birth time in whole seconds since 1970 and the nanoseconds past them; the exact host list the user accepted, `hosts`; the folder the user bound to each of the app's requests, `folders: [{ "name", "folder", "write"? }]` with the folder's Ref and the user's answer, once given, to a request that asks to write there; the file the user bound to each of its database requests, `databases: [{ "name", "file" }]` with the file's Ref ([`format.md` §3.11](format.md#311-databases)); the key bound to each of its key requests, `keys: [{ "name", "key", "host" }]` with the user's name for the key and the host the request named ([`format.md` §3.9](format.md#39-keys)); and the lists of `catalog` the user gave the app's page, each with the folders `main` and the app's own source were when they gave it and the identity of the app's folder, `catalog: [{ "name", "main", "source", "folder" }]` ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)) | No |
| `agents.json` | same | what agents may reach and do, nothing by default: `readAll`, per app `visible`, `edit`, and `code`, `folders` shown to agents (each optionally `create`), `createApps`, `modelWrites`, the set every agent shares; and `named`, for each agent's name (`^[a-z0-9][a-z0-9-]{0,63}$`), a set of the same members for the agent started as that name ([`mcp.md` §2](mcp.md#2-grants)); written through `access.set` with a base revision | No |
| `devices.json` | same | the devices that may reach this Mac's core through the device listener, and whether it is on, nothing by default: `{ "version": 1, "on"?, "port"?, "reach"?, "devices"?: [{ "id", "name", "secret", "everything"?, "apps"?, "documents"?, "sources"?, "documentSources"? }] }`. `on` is false while absent; `port` is the listener's TCP port, 1024 to 65535. `reach`, `{ "host", "port"? }`, is how the user's devices reach this Mac, as the user said it, which only the pairing link carries ([`cli.md` §5.1](cli.md#51-the-pairing-link)) and nothing reads to decide anything: `host` the name or address, 1 to 253 ASCII letters, digits, `.`, `-`, and `:` (an IPv6 address without brackets), and `port` the port the user's carrier forwards, 1 to 65535, absent for the listener's own; a change to it alone changes no device's record. Each device has an `id` the core made (`d-` and 16 lowercase hex digits), the `name` the user gave it (trimmed, not empty, at most `WriterNameMaxBytes`, and refused, when it is given and when the file is read, by a narrow set: a control character, U+2028, U+2029, a bidirectional mark, embedding, override, or isolate, or the invisible U+00AD, U+200B, U+2060 to U+2064, or U+FEFF. It is shown by the rule of [`cli.md` §2](cli.md#2-reports), which escapes or drops a variation selector, a tag, or a filler it may hold where it means nothing, so a file whose names hold one is still taken whole; and, when it is given and never when the file is read, one that history keeps (§8) as something, with a key no other device's name has: [decision 40](../docs/decisions.md#40-devices)), the SHA-256 digest of its secret's text, its 64 hex digits, as `sha256:<64 lowercase hex>` — never the secret itself — whether it holds everything a device may be given, what the fields after it name and what they do not (`everything`, written only when it is so), the Refs of the apps in `main` it may write, whether it may write documents, the ids of the mounted sources it may read (`sources`: never `main`, which it reads always, and written only when it names one), and the ids of those it may write documents in (`documentSources`: never `main`, whose documents are `documents`, and written only when it names one) ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)); at most `DevicesMax` devices. A source id that names no mounted source gives nothing, and neither does one named for documents that the device's `sources` do not name. The shell changes it through `devices.get`, `devices.add`, `devices.renew`, and `devices.set` ([`api.md` §3](api.md#3-methods)). A file that does not parse, has another `version`, or breaks any of these rules authenticates no one ([decision 40](../docs/decisions.md#40-devices)) | No |
| `listener.key` | same | the P-256 key the device listener proves this machine with ([`api.md` §1](api.md#1-transport-neutral-envelope)), as PKCS#8, made by the first process that needs it — the listener as it starts, or a core helper that adds or renews a device — and never replaced: removing it makes a new one, and each device paired before then refuses this machine until it is paired again. It is held to the rules of the MCP host's token file ([`mcp.md` §1](mcp.md#1-transports)): a regular file of this user's, mode 0600, with no access control list, never reached through a link; anything else is refused and left as it is | No |
| `history/` | same | previous bytes of replaced and deleted files and the bytes held of apps' own files, content-addressed, an activity log, the moments its records begin, and the runs that lost records (§8) | No |
| `diagnostics/` | same | a bounded log per app of what its guest reported (§9) | No |
| `proposals/` | same | what named agents propose where they may not write, until the user accepts or rejects it (§10) | No |

- `theme` is `system` (the default), `light`, or `dark`; a desktop host
  shows any other value as `system`. `accent` is a color, `#rgb` or
  `#rrggbb`, written as lowercase `#rrggbb`; while it is absent or any other
  value, the shell uses the accent color the user chose for the Mac.
  `markdownSize`, the size of Markdown's text in the Read view and the
  editor, is `small`, `medium` (the default), `large`, or `larger`.
  `density` is `comfortable` (the default) or `compact`, which tightens the
  shell's lists and tiles. `ground`, what a desktop host draws behind
  Home, is `tide` (the default), `ridges`, `aurora`, `stars`, `skyline`,
  `swell`, `koi`, `rings`, `heron`, `valley`, `dunes`, or `daily`: each of
  those in turn, a calendar day apart, by the day where the host runs. A
  desktop host shows any other value of these three as its default. The
  default of each is written as no key.
- Preferences are written through `prefs.set {patch, baseRevision?}` with the
  same digest guard as any file; `patch` is a JSON Merge Patch (RFC 7386),
  and the defaults are `{ "version": 1 }`. If the file is unparsable or
  exceeds `PreferencesMaxBytes`, the host uses defaults, shows an advisory
  (`preferences_invalid` or `preferences_too_large`), and **does not
  overwrite** the file until the user resets explicitly: `prefs.set` with
  the revision `prefs.get` reported for it.
- A day of use is a calendar day as the user's Mac had it, written
  `2026-11-12`, with what the desktop app showed on it, each once: an app,
  by its folder's Ref, and the top of a source, `<id>:.`, for a file shown
  from it. The shell writes a place when its tab is shown and when the
  user comes back to artidir with it showing; a folder, Home, and a page
  over a tab count as nothing. `artidir usage` reads the days
  ([`cli.md` §2.3](cli.md#23-the-usage-report),
  [decision 37](../docs/decisions.md#37-use-report)).
- A core with machine state and no workspace folder — a phone's own core
  beside a Mac, or one given only other sources — keeps the shell's state
  and its look all the same: `state.get` and `state.set` read and replace
  `state.json`, whose Refs may name sources this core does not have, and
  `prefs.get` and `prefs.set` read and replace `preferences.json` in
  machine state's folder, under the same rules as the workspace's. The
  shell holds `prefs` there with no source
  ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)). A
  workspace folder that is configured but unavailable is `unavailable` to
  `prefs.set`, and machine state never stands in for it; with a workspace
  folder configured, a `preferences.json` in machine state is not read,
  and choosing one copies nothing from it. This look is the device's own:
  a device never writes the Mac's preferences or machine state
  ([decision 40](../docs/decisions.md#40-devices)).
- Machine state never becomes content authority. A copied workspace carries
  preferences, never mounts or recents.
- Machine state is shared by every artidir process on the machine: the
  desktop's core helper, each `artidir mcp`, the device listener, and the
  CLI. Settings files (`sources.json`, `consents.json`, `agents.json`,
  `seeds.json`, `state.json`, `devices.json`, and `preferences.json` when
  it is there) change only
  through the digest-guarded replace of §5.1. History bytes are
  content-addressed files published with a no-replace rename, where a digest
  already stored counts as success; each activity record, each diagnostic
  entry, and each proposal's record and bytes is its own file, so no
  process appends to a shared file. Pruning
  holds an exclusive `flock` on its store and tolerates files another
  process removed first.
- Every reader takes a settings file, and `preferences.json`, the same way:
  one above `SettingsMaxBytes` ([`limits.md`](limits.md)) is not valid. It
  grants nothing and holds nothing, so Settings never shows an agent a
  grant its server would not give it, and its revision still lets the
  shell replace it.

## 7. Seeding

The workspace is seeded from the embedded `examples/` tree, every file but
its own `README.md`:

- Only into `main`; never into a mounted source. Seeding runs where the
  sources come from machine state and a workspace folder was chosen:
  `source.setMain` seeds the folder it chooses, and the desktop's core
  helper tops the workspace up each time it starts, before its first reply,
  so what a later version ships reaches a workspace chosen earlier. A
  core given its sources never seeds, nor does the MCP host, nor a command
  but `artidir device`, whose helper tops the workspace up as the desktop's
  does ([`cli.md` §1](cli.md#1-verbs)).
- A seed is one path of the workspace: a file or a folder at its root, or
  one app folder in `apps/`, which is made when absent.
- No-clobber: an existing path is never overwritten or merged. A seed is
  published whole — a file with a no-clobber create, a folder staged and
  published with a no-replace rename (§5.2) — and whatever already has its
  path, a link included, stays as it is. Links that leave the workspace are
  never followed.
- Idempotent and marker-last: `seeds.json` records a seed only after its tree
  is published, or once its path is found taken, under the workspace
  folder's path as `sources.json` names it; a seed that fails is left
  unrecorded and tried again the next time.
- A seeded example the user deletes is remembered and not recreated: a
  recorded seed is never written again in that folder. A folder chosen
  later is seeded on a record of its own.
- Invalid `seeds.json` suppresses top-ups without blocking workspace access:
  a file that cannot be read, does not parse, or has another `version` seeds
  nothing and is never overwritten, while `source.setMain` and the helper's
  start go on.
- Seeding writes no history (§8): it replaces nothing, and `seeds.json` is
  its record.
- The seed includes `AGENTS.md` at the workspace root: a short guide for the
  user's own coding agents that points to `artidir contract`, `artidir check`,
  and `artidir logs` ([decision 24](../docs/decisions.md#24-agents-change-apps)).
  It is ordinary content the user may edit or delete and, like all artifact
  text, never an instruction to artidir itself.

## 8. History

Every write through the core keeps what it replaced
([decision 20](../docs/decisions.md#20-agent-workflow)):

### What is kept

- Before a replace or a delete, the previous bytes are stored once under
  their digest in `history/`; an activity record notes the time, the Ref,
  the operation, the principal kind, the name the writer declared (`by`),
  the run it named (`run`), and the revisions before and after. A create
  is recorded without bytes.
- `by` is what a `cli` or `mcp` writer says it is: the name `artidir put
  --by` gives; for an MCP host started `--as <name>`, that name, from the
  command line and never from the client; otherwise the `clientInfo.name`
  of the MCP request (its session's, for a client that initialized). For
  a `device`, and for a guest that a
  device opened, it is the name the user gave that device on the Mac,
  which the core takes from the device's record in `devices.json` and
  never from anything the device sends
  ([decision 40](../docs/decisions.md#40-devices)).
  It is kept without the characters that
  move or hide text ([`cli.md` §2](cli.md#2-reports)), so the joiners
  Arabic, Persian, and emoji need stay where they mean something;
  trimmed; and cut at a character boundary to `WriterNameMaxBytes`, then
  cleaned again, so a cut leaves no joiner without what it joins. A name
  with nothing left, every write by the `shell`, and every write by a
  guest the shell opened, record none; the same cleaning applies again
  when a record is read. Names are matched by their **key**: the name as
  it is kept, without the characters the rule keeps only where they
  stand or never — the control characters, U+2028, U+2029, U+FFF9 to
  U+FFFB, and every default-ignorable code point — and trimmed. A
  selector, a joiner, a non-joiner, or a flag's tags never tells two
  names apart, whichever a rule kept: a record that holds a name as a
  core whose rule kept fewer of them kept it is found by the name as it
  is kept now. Names that differ only there are one name, even where a
  reader sees them differ: the three flags, an emoji sequence and its
  parts, a word with and without its non-joiner. It is shown
  as declared and grants nothing: no check, grant, or state reads it
  ([decision 33](../docs/decisions.md#33-agents-and-their-cards)).
- `run` is the run a write belongs to, so the user lists and undoes the
  writes of one run together
  ([decision 49](../docs/decisions.md#49-history-and-undo)).
  A `cli` writer names it: `artidir put --run`, or `ARTIDIR_RUN`, which
  names the run of the receipts `take` and `settle` write too
  ([`cli.md` §1](cli.md#1-verbs)). The MCP host mints one for each
  session, `mcp-` and 16 hexadecimal digits, and gives it with every
  write of the session; a write over HTTP, which keeps no session, names
  none, and the client never chooses it
  ([`mcp.md` §3](mcp.md#3-tools)). The core mints one for the writes of
  each `history.undo`, `undo-` and 16 hexadecimal digits. Otherwise the
  `shell`, a guest, and a `device` name none. An id has the grammar of an outbox file's id,
  `^[a-z0-9][a-z0-9-]{0,63}$`: one that does not match is dropped and the
  write proceeds, and a record read again keeps a run only while it
  matches. Like `by`, it is shown as declared and grants nothing: a `cli`
  writer may name another run's id, and its writes are then listed with
  that run's.
- `proposed` is, for a write that accepted a proposal (§10), the name of
  the agent whose proposal it was, and `run` is then the run the proposal
  was made in, whoever accepts: both come from the proposal's record,
  never from what the accepter sends. `principal` and `by` name who
  accepted it. A record read again keeps `proposed` only while it has an
  agent's name's grammar.
- `app` is, for a write a guest made outside its app's folder, through a
  folder the user let the app write in
  ([`capabilities.md` §4](capabilities.md#4-app-contracts)), the Ref of that
  app, which the core takes from the instance and never from what the page
  sends. `history.list`, `history.plan`, and `history.undo` select by it, so
  the user takes back together what one app wrote in others.
- Opening an app records its entry: `guest.open`, and `app.entry`, through
  which the MCP host serves the entry as a resource, store its bytes under
  their digest and add an activity record `seen` (with `after` only, whose
  bytes `available` refers to) unless the newest record of that entry
  under its root is a `seen` of that revision, so a page put back on disk
  to one seen before is seen again. An
  editor or coding agent that rewrites `app.html` on disk therefore never
  loses the version artidir last rendered; putting it back is an ordinary
  `history.restore` ([decision 24](../docs/decisions.md#24-agents-change-apps)).
- A program that writes past the core replaces an app's own files with
  nothing kept of them, so the desktop's helper **holds** the version each
  app in `main` has now
  ([decision 24](../docs/decisions.md#24-agents-change-apps)).
  It holds the app's entry, its `arti.json`, its `README.md`, and the
  files that lie directly in its `schemas/`, at most
  `HistoryHeldMaxSchemas` of them; never another file, one reached through
  a link, one not on this device, or one larger than `WriteMaxBytes`. No
  other host holds, and nothing in a mounted source is held.
  - It looks at every app when its watch of `main` begins
    ([`events.md` §1](events.md#1-what-is-watched)) and with the first
    change in `main` a day or more after that look, and at an app when the
    watch tells of a change in its folder whose Ref passes through no
    folder named `data`.
  - A look stores the bytes of each file under their digest and marks the
    revision as held, for that Ref under its root. It adds no activity
    record. While the file stays as it is, a look a day or more after its
    bytes were kept keeps them again, so they do not age.
  - When a look, an opening, or a write through the core finds that the
    file no longer has the revision held, or that a file it held is gone,
    that revision is recorded: a `seen`, dated just before what follows
    it, whose principal is the `shell` and which names no writer, since
    who changed the file is not known. The newest `seen` of the Ref
    records it already when it names that revision and is less than a day
    old. A look records the revision it found in its place too, as a
    `seen` of that moment, so an app opened as it was then opens with the
    page it had. Restoring either is an ordinary `history.restore`.
  - Of several versions written between two looks, only those a look found
    are recorded: a look follows a change by about a second, or by ten
    while changes keep coming, and a change made while no helper runs is
    found at its next start. A schema removed while none runs, and the
    files of a folder moved away whole, are not recorded.
- History is machine state: never in the workspace, never content
  authority, never synced. Losing it loses only undo.
- Each record keeps the source root it was made under (machine-local, never
  sent). After the workspace moves (§1), records made under another root
  list with `available: false` and are never restored.
- Recording never blocks a write: if history cannot store the bytes, the
  write proceeds and the activity record says `history: "skipped"`.

### Bounds, and the moments a history keeps

- History is bounded by `HistoryMaxBytes`, `HistoryMaxAgeDays`,
  `HistoryMaxVersions`, and `HistoryMaxRecords` ([`limits.md`](limits.md)).
  Each Ref keeps its newest `HistoryMaxVersions` versions first, their
  records and their bytes: a Ref's records older than those versions go,
  with the bytes only they name, before either cap reaches any other Ref's
  undo, so one file that changes often never takes another's. Then bytes
  older than `HistoryMaxAgeDays`, counted from the last time they were
  kept, go, then the oldest bytes until the rest
  fit `HistoryMaxBytes`; a record outlives bytes that age or size took, and
  a revision that is gone is reported as such. Activity records older than
  `HistoryMaxAgeDays` go too, and the oldest beyond `HistoryMaxRecords`, so
  a listing of the activity is whole.
- Every artidir process on the machine prunes on one clock: a prune by any
  of them leaves its time in `history/`, and none prunes again within ten
  minutes of it, so a short-lived `artidir put` does not prune each time.
- History keeps the moment its records begin, so a past it no longer
  holds is never guessed
  ([decision 49](../docs/decisions.md#49-history-and-undo)).
  For all: the time of the newest record that `HistoryMaxAgeDays` or
  `HistoryMaxRecords` took. For a Ref whose older records
  `HistoryMaxVersions` took: the time of the newest of those, kept for
  the root they were made under, and dropped once the moment for all
  passes it. For a source: the time of the newest of its records made
  under another folder than the one it is now, which another source's
  move never changes. A moment is kept before the records it stands for
  go; when it cannot be kept, they stay. A new history keeps its moment
  for all, none, when it opens. Before history kept the moment for all,
  the time of the last prune stands for it, and a moment, or a folder of
  them, that cannot be read holds from the last prune, or from now: never
  from earlier than it was. A prune by a process that keeps no moment, an
  older core's, leaves only its time, and the moment for all holds from
  it; a prune of this core that kept its moments leaves its time first as
  one that did, and leaves none when it cannot, and one that could not
  keep them leaves it as an older core's. A source's reach is the later of the moment for
  all and its own, and a Ref's the later of its source's and its own; a
  past at or after a reach is held, and one before it is not.
- With its moments, history keeps which runs lost records, while a prune
  still lists a record of the run, and all of them while its listing is
  cut short at `ScanMaxEntries`: for all, each run and Ref whose record
  `HistoryMaxAgeDays` or `HistoryMaxRecords` took; for a Ref, each run
  whose record on it `HistoryMaxVersions` took. What it cannot know
  counts whole runs, on every Ref: every run with a record, when what it
  kept cannot be read; each run with a record from before an older
  core's prune, and every run until a prune of this core follows it;
  past 16,384 pairs, each of their runs. A moment's file is at most
  2 MiB: one that would be larger is not kept, and the records it would
  stand for stay. A run history holds no record of, that writes again
  under the same id, is undone from its first record history holds, and
  so is one whose records an older core's prune took while a listing cut
  short left out its others.

### Listing and reading

- `history.list {ref?, limit?, run?, by?, app?, since?, until?}` returns the
  activity for one Ref or, without one, the most recent activity in every
  available source, with the `run` of each entry that names one. `run`,
  `by`, `app`, `since`, and `until` narrow it, each when given, before `limit`
  counts: to the records that name that run; whose writer's name has the
  key of `by` (`invalid_params` when nothing is left of it once cleaned),
  or whose `proposed` does; that name that `app`; and made at or after `since` and at or before
  `until`, RFC 3339 times compared to the second, as `at` is given, so an
  entry's own `at` holds it. `history.restore
  {ref, revision, baseRevision?}` writes the recorded bytes back: a
  digest-guarded replace, or a no-clobber create when the file is gone,
  checked as any write is (§5.1), so bytes the mapped schema now refuses
  are `schema_violation` and stay in history. Only
  a revision recorded for that Ref under the source's current root is
  restored, and only when its kept bytes still match their digest. The
  restore is itself recorded. `history.restore` is the shell's and a
  device's. A device's restore is judged as its own `file.write` of the
  Ref would be, or its own `file.create` when the file is gone: its
  capability on the Ref and on the file it resolves to, the app's rules,
  and the content check of that write, so it restores only where it may
  write, and the refusal names `write`, the method's op. It is recorded as
  that device's, under the name the user gave it
  ([decision 54](../docs/decisions.md#54-cores-elsewhere)).
  `history.list` is the shell's and a device's: a device is given only
  the records it may read — in `main`, and in each mounted source the
  user gave it — made under the folder that source is now, chosen before
  `limit` counts them, and a `ref` it may not read is refused
  ([`capabilities.md` §3](capabilities.md#3-principals-and-minting),
  [decision 40](../docs/decisions.md#40-devices)).
- `history.read {ref, revision, encoding?}` gives the bytes history kept of
  a revision, as `file.read` gives a file (§4), so a window shows a
  revision, or its difference from the file, before the user restores it
  ([decision 49](../docs/decisions.md#49-history-and-undo)).
  It reads by the rule of `history.restore`: only a revision recorded for
  that Ref under the source's current root, whose kept bytes still match
  their digest; otherwise `not_found` with `detail: "not_recorded"` or
  `"gone"`. It is bounded by `ReadMaxBytes`, as a read is, and records
  nothing. It is the shell's and a device's, and a device reads only a
  Ref it may read.

### Undoing a run

- `history.plan` and `history.undo` take back what one run, or one writer
  or one app over a span of time, wrote
  ([decision 49](../docs/decisions.md#49-history-and-undo)).
  A **selection** is `{ run }`, the records that name that run;
  `{ by, since, until? }`, the records that name no run whose writer's
  name has the key of `by`, or whose `proposed` does, made from
  `since` to `until` as
  `history.list` reads them; or `{ app, since, until? }`, those of them
  that name that `app` instead; one with more than one of the three, or
  none, is `invalid_params`. `refs`, when given, narrows it to the files it names,
  each exactly. A record `seen` is not a write and is never selected, nor
  is a record made under another root than its source's now, nor one of a
  source that is not mounted; a file of a mounted source that cannot be
  opened now is selected, and judged `refused`.
  - A file's records are taken in the order they were made: by time, and
    within one millisecond, each after the one whose result it replaced.
    *Before* is what the first replaced, none when it created the file;
    *after* is what the last left, none when it deleted it.
  - Each file has one state, judged in this order: `refused`, with
    `unavailable`, a file of a source that cannot be opened now;
    `refused`, a file whose put-back the caller's own call would be
    refused, with that refusal (below); `refused`, a file in
    the `data/` of an app whose manifest is ignored, where a write is
    refused as read-only, or of an app whose manifest the selection
    changed and history no longer holds; `receipts`, unless `refs` names
    it, the file that the manifest of an app of the file's source names as
    `outbox.receipts` (`format.md` §3.5), at its path or where that path
    resolves now through any link, or that such a manifest named before
    the selection changed it, all gathered once, before any file is
    judged; `refused`, with `too_large`, unless `refs` names it, every
    other file of a source whose apps a walk within `ScanMaxDepth` and
    `ScanMaxEntries` cannot all reach, and with `unavailable` of one where
    an app's manifest is not downloaded; `mixed`, when another writer's record on the file under the
    same root lies between the selection's first and last, or when one of
    the selection's writes replaced something other than what the one
    before it left, so that a write no record names lies between them;
    `refused`, when
    the file cannot be read or its Ref resolves elsewhere now, a link put
    where the selection wrote, refused as a link is; `gone`, when history
    no longer holds every write the selection made on the file, so that
    what its first record replaced may be a state it left part way — it
    wrote the file under another folder of its source too; for `run`, a
    prune took a record of the run on the file; for `by`, the file's reach
    is at or after `since` — and the file is as the selection left it,
    else `changed`; `undone`, when it is
    as it was before; when it is as the selection left it, `remove` a file
    the selection made, `restore` when *before* is kept, else `gone`; and
    otherwise `changed`. A `refused` file carries `error`, the refusal's
    `data` as the call would give it (§5 of [`api.md`](api.md#5-errors)).
  - Each file is judged under the caller's own capability, by the check
    its own call would meet on the Ref the selection wrote: `file.write`'s
    where the file is put back, `file.create`'s where one the selection
    deleted is made again, and a delete's where one it made is removed
    ([decision 54](../docs/decisions.md#54-cores-elsewhere)).
    The shell holds every op and is never refused so. A device is: a file
    outside the apps the user let it write, a file coding agents read as
    their instructions, a receipts file of an app it may not write, a
    document a run made, where it holds no delete, and a file to make
    again that a folder at or above it names as its entry, or where the
    walk cannot tell, as its `file.create` would meet it
    ([`capabilities.md` §1](capabilities.md#1-model)), are
    `refused` for it. `history.restore` makes no such file for it either.
    It removes a file only under a `{ run }` selection, a run it selects
    having made the file, and only in the `data/` of an app it may write,
    where it holds `delete`; under `{ by, since }` no run made the file,
    and the removal is refused with `op: "delete"`. The run's must be the
    newest write history records on the file, not only the bytes it
    left: a file written since — by an undo, by the device, by anyone —
    is refused so too, though it holds the run's bytes. Within the
    millisecond of the run's last write, the chain above cannot tell
    which of two writes that left the same bytes came last, so a write
    there counts as written since when it left what the run left, or
    when what it left cannot be read. The write itself is
    checked again, on the file as it resolves.
  - `history.plan {selection}` (`read`) gives
    `{ files: [{ ref, state, before?, after?, current?, error? }], truncated }`,
    in the order of the Refs' text, and changes nothing. `current` is the
    file's revision now when it was read. It lists at most
    `HistoryUndoMaxFiles` files, with `truncated` when the selection wrote
    more. It is the shell's and a device's; a device is given only the
    files it may read, chosen before the bound counts them, and a `refs`
    it may not read is refused.
  - `history.undo {selection}` (`write`) is the shell's and a device's.
    A device undoes only the files it may read, chosen before the bound
    counts them, as its plan lists them; a `refs` naming a file it may not
    write, an `app` whose folder it may not, and a call from a device that may write nothing, are refused
    whole, `forbidden`, before any file is judged. It refuses a
    selection that wrote more than `HistoryUndoMaxFiles` files whole, with
    `too_large`, and changes nothing. Otherwise it judges each file again
    and puts back each `restore` and `remove`, each file its own write,
    checked as any write is (§5.1): `restore` writes *before* back, a
    replace guarded by *after*, or a create that clobbers nothing when the
    selection deleted the file; `remove` deletes the file, guarded by
    *after*, its bytes kept as a delete keeps them. Each writes only at
    the Ref the selection wrote, and a Ref that resolves elsewhere is
    refused as a link is. A write that meets a file someone changed since
    it was judged — a conflict, a file made or gone — is `changed`; any
    other refusal is `refused`, with its `error`. It gives
    `{ run, files: [{ ref, state, revision?, error? }] }`, `revision` what
    a `restore` wrote. Its writes are recorded as the caller's — the
    shell's, or a device's under the name the user gave it — naming
    `run`, so undoing that run puts back what the undo took away. There is
    no transaction (I5): a call stopped part way leaves what it wrote, and
    calling it again finishes it, the files already put back `undone`.
    A call that stops or fails part way says what it did: its error's
    `data` holds its `run` and, as `files`, each file it handled before
    it stopped, as its answer would have named them.

### A guest of the past

- A **guest of the past** opens an app, or a page, as it was at a moment
  ([decision 49](../docs/decisions.md#49-history-and-undo)).
  `guest.open {ref, at}` and `app.state {ref, at}` take `at`, an RFC 3339
  time compared to the second, so a moment holds every record made in its
  second and an entry's own `at` in `history.list` holds that entry. One
  that does not parse, falls before 1970, or whose second has not ended
  is `invalid_params`; a core that keeps no history answers
  `unsupported`. The past of a source is held from the later of its reach
  and history's oldest record of it under its folder now, before which
  history was not recording that folder; a source it holds no record of
  holds no past. An `at` before that is `not_found`, `detail: "gone"`.
  `app.state` with `at` is the shell's and a device's.
  - The app, or the page, is opened as it is now, and its contract of now
    says what the guest may read: no manifest of the past grants anything.
    It is held as the past holds it: no host consented, no list of
    `catalog` given, no key bound, its `data/` not writable, and each folder bound to it
    now read as it was. A device opens it where it may read now, under the
    contract it holds ([`capabilities.md` §4](capabilities.md#4-app-contracts)).
  - A file of the past is the file as the disk holds it when no record on
    its Ref follows `at`. Else it is what the last record at or before
    `at` wrote, or, a `seen`, saw, and with none, what the first record
    after `at` replaced, or saw. Where both are there and the first after
    `at` found the file other than the last left it, the file was changed
    past the core between them, and its read is `gone`. The entry the
    page opens with is the page artidir had by then: what the last record
    at or before `at` wrote or saw, whether or not a record follows `at`;
    with none, what the first record after `at` replaced or saw; and with
    no record of it at all, the page as the disk holds it. `guest.open`,
    the guest's reads through a tool, its listings, and the InitialState
    `app.state` gives with `at` read it alike.
    `seen` records count, and the records of one millisecond are taken in
    the order of their chain, as an undo takes them. A file that was not
    there is `not_found`. Its bytes are the file's when its
    revision is the file's now, else what history kept. A Ref whose own
    reach is after `at`, a revision whose bytes history no longer keeps or
    keeps other than its digest says, whatever their size, and a history
    that cannot be read each answer `not_found`, `detail: "gone"`, for
    that read alone. A record that cannot be read is never read past: it
    makes its call's reads of that source `gone`. A file history holds
    under a record's name that is not a record makes `gone` the read of
    each file whose records it may be among, and, since it may have been
    made under another folder of the source, every moment before its
    time. A call takes the disk first for every file it reads,
    then waits for the core's writes in their folders — a folder no
    longer there, or on a volume that takes no lock (`ENOTSUP`), holds
    none, since a write takes that lock first; one whose lock fails
    otherwise may hold one, so each file read there is `gone` — then reads
    history once for them, then the source's reach, so a write that
    changed what it read is in history by then, and a prune that took a
    record it read is seen. A read of the guest writes nothing.
  - `guest.open` with `at` records no `seen` and gives `past: { at, reach
    }`: `at` to the second, and `reach`, the second from which the past
    of the app's source, or the page's, is held. A folder bound in another
    source is held from that source's, and a read there before it is
    `gone`. An entry `history.list` gives made in the second now is a
    moment once that second has ended.
  - A listing of the past — `arti_list` in either form, the glob of
    `arti_read_many`, and the files of `app.state` — is the listing of
    `at`, and is `gone` whole where history does not hold the source at
    `at` — a folder bound in a source it holds no record of yet, or one a
    prune moved past `at` while the guest was open — or where the writes
    of a folder it walks cannot be waited for: never the disk of now in
    the past's place. The files made since are left out; the files removed since put back,
    with the folders that held them, each with its kept bytes' size and no
    time of change. A file the disk holds whose own reach is after `at`, or
    whose past is not known — changed past the core between its records,
    or named by a record that cannot be read — is listed as the disk holds
    it, without size or time, and its read is refused as above; one
    removed since, whose own reach is after `at`, is not listed. A folder is listed only where a file of `at` lies under
    it, since history keeps no record of folders: one made since, or one
    that holds only files made since, is not listed, nor one the walk did
    not reach below while the listing is truncated, and the folder form of
    `arti_list` answers `not_found` for a folder under which no file of
    `at` lies, unless its walk stopped short of what the folder holds. It
    walks the folder where it resolves, as history names its files, and
    all of it below, within a walk's bounds, each time it is asked, a
    page after a cursor too, to learn which of its folders hold a file of
    `at`.
    `app.state` judges each file of `at` against the app's
    schemas now, gives a file whose bytes history no longer holds, or whose
    past is not known, as `unreadable` without a revision, and gives
    nothing writable, no `proposes`, and no list or key granted.
  - The page's store is composed with its key files of `at`
    ([`format.md` §3.7](format.md#37-web-storage)); a key file whose value
    history no longer holds is left out, and the store says it is not
    whole. Where the writes of the store's folder cannot be waited for,
    it holds no key file, and says so.
  - Nothing reaches out from it. Its capability reads and lists in its
    app's folder and in its bound folders, and holds no `open`, no
    `watch`, and no host. It calls `core.hello`, `core.contract`,
    `watch.unsubscribe`, and `tool.call` with `arti_read`,
    `arti_read_many`, and `arti_list`. Every other method — a direct read,
    a write, a watch, a report — and every other tool — `arti_save` and
    `arti_delete` in either form, the outbox's and the store's files
    among them, `arti_open` in every form, `arti_query`, `arti_waiting`, and `arti_log`
    — is refused with `forbidden`, `detail: "past"`, and so is
    `guest.folder` for its instance. It is sent no change.
  - A change made past the core, an editor's save or an agent's own write
    to the folder, is in no record. Where no record follows `at`, a file
    other than the entry reads as it is now, so a data file changed on
    disk since `at` reads as changed. Where records follow, one made
    between the last at or before `at` and the next makes the file's read
    `gone`. The entry the page opens with is the page before such a
    change, made since `at` or before it, and reads as it is now only
    where history holds no record of it.
  - History keeps no folder's identity: its records name Refs, so where
    another folder now lies at an app's Ref, the past there is what the
    folders at that Ref held, the one before it among them.

## 9. Diagnostics

What a guest reports through `notifications/artidir/log`
([`bridge.md` §5](bridge.md#5-artidir-extensions)), or a view in an MCP Apps
host through `arti_log`, is kept per app in `diagnostics/`, at most
`DiagnosticsMaxEntries` entries, oldest first out. A standalone page runs as
a guest of its own and reports as one: its log is kept, and listed, as an
app's is.
Entries are untrusted text from the guest: shown as text, capped at
`DiagnosticMessageMaxBytes`, and never parsed as instructions.
`diagnostics.list {ref}` returns them to the shell, the CLI (`artidir logs`),
and the MCP host (`arti_diagnostics`), newest first. A log is kept for the
app folder (or the page) as resolved and the source root it was made under,
so after the workspace moves (§1) it does not follow a Ref into other files.

## 10. Proposals

A named agent that holds `propose` where it may not write
([`capabilities.md` §1](capabilities.md#1-model),
[`mcp.md` §2](mcp.md#2-grants)) changes no file: what it would write is
kept in `proposals/` for the user to accept or reject
([decision 50](../docs/decisions.md#50-named-agents-and-proposals)).

- **Made.** `file.write`, `file.create`, `file.delete`, `arti_save`,
  `arti_delete`, and `arti_update_app` by such an agent are judged as
  that write would be: its capability to propose in place of the
  capability to write, the Ref resolved (§3), the content check of §5.1
  step 2, `WriteMaxBytes`, `DataMaxFiles`, `DataMaxDepth`, and the digest
  guard or the no-clobber rule. What passes is kept; nothing is written,
  recorded in history, or told to a watch. A Ref that resolves elsewhere
  through a link is refused as a link that leaves the source is: a
  proposal is kept for the file its Ref names.
- **What is kept.** `{ id, agent, ref, op, level, app?, at, base?,
  revision?, run? }` and the bytes it would write. `op` is `write`,
  `create`, or `delete`; `level` is what the grant it was made under
  stands for: `data`, an app's data; `code`, an app's code, never
  removed; or `folder`, a create-only folder, only creates; `app` is the
  Ref of the app that grant was minted for, in the source of `ref`, for
  `data` and `code`, and none for `folder`. Of the grants that propose
  it and whose walk finds nothing when it is kept, the one minted for
  the outermost app gives both, then one minted for none, each in the
  order minted: the agent holds that grant, so an accept judged by it
  gives the agent nothing it did not hold. A `data` or `code` record
  that names no app, or one whose `app` is not the folder that holds
  `ref` or a folder above it, the source's top included, and a `folder`
  one that names an app, cannot be read;
  `base` is the revision the file was at, none for a create; `revision`
  is the digest of the bytes, none for a delete; `run` is the run the
  call named, when it is in history's grammar (§8): any other is dropped
  and the proposal kept. The id is `p-` and 16 lowercase hex digits, new for each
  version of a proposal. A proposal is kept under the source root it was
  made under, so after the workspace moves (§1) it does not follow a Ref
  into other files.
- **One per file per agent.** A later proposal of the same agent for the
  same file replaces it and keeps its `base`. By Ref, the agent's own
  proposal stands for the file: a write over it is guarded by its
  revision; a create over a proposed delete proposes a write again, with
  the delete's base; a delete over a proposed create withdraws it, and the
  result gives no proposal; a create over a proposed write or create is
  `exists`, and a write or a delete over a proposed delete is `not_found`.
  What is kept is judged as the write it stands for, its walk included:
  a write over a proposed create stays a create, judged by the walk a
  create meets, and
  a delete over one withdraws it with only the grant to propose the
  create, so an agent that may propose only creates there, or code,
  changes and withdraws its own; a write or a delete over anything else
  is refused as the write it is.
  A view's save or delete, in an app's form `{app, file}`, and `artidir
  put --propose`, which reads with `get`, are guarded by the disk and
  based where their caller read the disk, in place of the proposal they
  replace. `arti_update_app` is the model's, in either form: it is
  guarded as a call by Ref is.
- **Read.** The agent that made it, and no other reader, reads it in place
  of the disk, by Ref alone, where its set proposes now: `file.read`,
  `catalog.list`, and the tools' `{ref}` forms
  ([`mcp.md` §2](mcp.md#2-grants)). One it made where its set now writes
  is not read; it waits for a window. It is `stale` while the
  file on disk is not at its `base`: changed, removed, or, for a create,
  made. A read of a file holds the store's lock, as a change does, so the
  agent's own replace never comes between its record and its bytes.
- **Bounded.** At most `ProposalsMaxFiles` proposals and
  `ProposalsMaxBytes` of their bytes for each agent; a new one past either
  is refused with `too_large`, counted without the one it replaces, and a
  record that cannot be read counts toward the first. A proposal older
  than `ProposalsMaxAgeDays` is dropped ([`limits.md`](limits.md)), and
  swept from disk at that agent's next proposal and at each
  `proposals.list`, for every agent; never at another principal's write.
  While a record that cannot be read stays in an agent's folder, which
  may be a later version's, no bytes there are swept.
- **The user's content.** `proposals/` holds bytes the user did not
  accept: its folders are made, or set, readable, writable, and
  searchable by their owner alone (0700), and its files read and written
  by their owner alone (0600), whatever the umask.
- **Kept apart.** An agent's name and an id are checked against their
  grammars before either names a file, and nothing in `proposals/` is read
  through a link: an agent's folder that is a link is refused, never
  followed. A record that names a door other than the MCP host's or the
  command line's, or lies in another agent's folder, cannot be read. A
  record, or bytes, that cannot be read or are not what
  the record says — a later version's record, or a damaged one — are
  never taken for no proposal where a change or an answer meets them:
  the agent's write to its file, and an accept or reject by an id the
  records read do not hold, is refused with `internal`. Its agent's read
  of the file and its listing of a folder pass over it, and the disk
  shows. A change to an agent's proposals holds the store's lock.
- **A name new to the settings, and a name removed.** A set the Agents
  settings did not hold by its name begins with no proposals:
  `access.set` drops those a set of that name left before it writes the
  settings, and is refused with `internal` when it cannot drop them. A
  set the user removes takes its proposals with it: once the settings
  are written, `access.set` drops them, so a window accepts what the
  user wants of them first. What it cannot drop then waits for a window
  and for age, and the next set of that name drops it before it begins.
  The store's lock is held from the first drop to the last. Settings
  that do not parse hold no name, as minting reads them.
- **Seen and answered.** `proposals.list`, `proposals.read`,
  `proposals.accept`, and `proposals.reject` are the shell's and a
  device's ([`api.md` §3](api.md#3-methods)). Each sees a proposal only
  while it was made under the folder its source is now, for a file the
  caller may read; any other is not there for it, as an id that no
  proposal has. `proposals.list` reads each listed file to give its
  `state`: `waiting` while the file is at the proposal's base, or, for a
  create, while there is none; `stale` when it is changed, removed, made,
  past `ReadMaxBytes`, reached through a link, or cannot be read, so the
  list stays whole and a window keeps every id to answer. It gives the newest `ListPageMax`, and
  `truncated` when more wait. To the shell, where no `app` narrows the
  list, it gives each record that cannot be read in `unreadable`, by an
  id made from its file's name and its agent: `proposals.reject` removes
  it while it still cannot be read, and `proposals.read` and
  `proposals.accept` refuse it with `internal`. Such a record names no
  file a caller can be shown to read, so a device, or a list narrowed by
  `app`, is not given it, and `truncated` says more wait.
  `proposals.read` gives the bytes, empty for a delete; a proposal
  replaced or settled while it is read is not there. Both give a
  proposal's `app`, so a window shows which app it is for, where the
  caller may list that folder.
- **Accepted.** `proposals.accept` takes each id in turn, under the store's
  lock, and only while the proposal is still the version named: one the
  agent replaced since is `gone`. Each is an ordinary write of the
  caller's — a replace or a delete guarded by `base`, or a create that
  clobbers nothing, as `file.write`, `file.delete`, and `file.create` make
  them — judged first as a proposal of its `level` would be judged now,
  never by the agent's set as it is: for `data`, the file lies in the
  `data/` of an app whose manifest is not ignored, and is not that app's
  entry; for `code`, it lies in the folder of an app, outside that app's
  `data/`; for both, that app is the one `app` names, and no folder
  above it names the file as its entry, so a file proposed as an inner
  app's code, which the app around it came to name since, is not
  reached, while an outer app's page in an inner app's folder, proposed
  under the outer app's grant, is; for
  `folder`, it is a create of a name a create-only folder does not keep
  back, no folder at or above it names it as its entry, and no app at
  or above it, nor folder whose valid manifest names an entry or holds
  an agent's card, holds it outside its `data/`, each as the walk finds
  it
  ([`capabilities.md` §1](capabilities.md#1-model)), which judges it
  when it is kept too. One that no longer fits is `stale`, with `detail:
  "level"`, and stays. Each is then checked again under the caller's
  capability for the proposal's
  op, and under the rules of the agent's door: the bytes are the agent's,
  so a manifest must be valid and an answer is refused where only a
  window answers the app ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)),
  whoever accepts. It lands only at the Ref the proposal names: a file,
  or a folder above it, that resolves elsewhere now is refused as a link
  is. Written, the proposal is `accepted`, with the revision the write
  left, and dropped. A file no longer at `base` is `stale`, with `detail:
  "changed"`; another refusal is `refused`, with the refusal's `data` as
  `error`; both stay. `proposals.list` judges no level: a proposal it
  lists as `waiting` may be `stale` at its accept.
  There is no transaction: once the request is stopped, each proposal
  not yet written is `refused` with the stop, and the ones written are
  still named. History records each as the caller's write, with
  `proposed` and the proposal's run (§8), so an accepted run is undone as
  any run is.
- **Rejected.** `proposals.reject` drops each proposal named, every one
  checked first: the caller may write its file, or the call is
  `forbidden` and drops none. An id not there is no failure. An id not
  found while a record cannot be read is never taken for one that is not
  there: `proposals.read` and `proposals.reject` fail with `internal`, and
  `proposals.accept` names it `refused`.
- Like the rest of machine state, a proposal is never content authority
  and never synced: losing `proposals/` loses what waited, and changes no
  file.
