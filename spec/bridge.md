# Bridge v2

This file owns the protocol between a guest (workspace HTML running in a
sandboxed iframe) and its host. Bridge v2 is the **MCP Apps dialect**
(extension `io.modelcontextprotocol/ui`, stable specification 2026-01-26)
plus a small artidir extension. One guest therefore runs unchanged in the
artidir desktop host and in any MCP Apps host served by `artidir mcp`
([decision 5](../docs/decisions.md#5-protocols)).

Reference: MCP Apps specification,
`github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx`.
Where the MCP Apps spec and this file differ, this file states the
difference explicitly; otherwise the MCP Apps spec governs.

## 1. Transport

- JSON-RPC 2.0 messages over `window.postMessage` between the guest and its
  parent. In the desktop host the parent is the guest-host page of the
  guest's container ([`rendering.md` §1](rendering.md#1-guest-container)).
- The guest-host page accepts a message only when `event.source` is exactly
  its guest frame's `contentWindow`. Origin strings are not authority (the
  guest's origin is opaque). It relays the message's JSON text unchanged to
  the native bridge host, and posts host messages to the frame.
- The native bridge host accepts a relayed message only through its handler
  in the private content world, only from the main frame of that instance's
  own web view (checked with the message's frame information). The web view
  identifies the instance; nothing in the message does.
- The guest accepts messages only from `window.parent`.
- Message size ≤ `BridgeMessageMaxBytes`; ≤ `BridgeInFlightMax` outstanding
  requests per instance ([`limits.md`](limits.md)). A larger message is
  dropped, answered with `too_large` (`-32013`, `data: { reason, limit,
  actual }`) when it is a request; a request past the budget is answered
  with `busy` (`-32020`).
- The desktop host reads each message once, strictly: one JSON object, no
  key repeated in any object, at most 64 levels deep; anything else is
  dropped, and a request without `"jsonrpc": "2.0"` is answered with
  `invalid_request`. What it forwards to the core — a tool call's `params`,
  a log entry — is those exact bytes, so number literals and key order
  arrive as the guest wrote them, and the part it checks is the part it
  forwards. The core's answers reach the guest as the core's own bytes.

## 2. Handshake

```text
guest → host   request       ui/initialize { protocolVersion, appInfo, appCapabilities }
host  → guest  result        { protocolVersion, hostInfo, hostCapabilities, hostContext }
guest → host   notification  ui/notifications/initialized
host  → guest  notification  ui/notifications/tool-input   { arguments: { app } }
host  → guest  notification  ui/notifications/tool-result  { structuredContent: InitialState }
```

The host sends nothing before `initialized`. A contract change on a clean
guest destroys the instance and starts over.

`hostContext` follows MCP Apps (`theme`, `styles.variables`, `displayMode`,
`availableDisplayModes`, `locale`, `timeZone`, `platform`,
`containerDimensions`) and adds `"artidir": { "bridge": 2 }`.

The desktop host lists `"artidir/live": {}`, `"artidir/dirty": {}`,
`"artidir/folders": {}`, `"artidir/folder-open": {}`,
`"artidir/folder-edit": {}`, `"artidir/waiting": {}`, `"artidir/offer": {}`,
`"artidir/databases": {}`, `"artidir/send": {}`, and `"artidir/download": {}` in `hostCapabilities.experimental`, the one place the MCP Apps schema admits
features of its own (it refuses unknown keys such as `extensions`) — each
only while it implements it: `artidir/live` while it sends `changed` and
`stale` (§5), `artidir/folders` for an app, whose requests the user
may bind there (§4), `artidir/folder-open` for an app, while it opens
a file of a bound folder in a tab (§4), `artidir/folder-edit` for an
app, while its toolbar offers to edit the file of a bound folder the app
says it shows (`showing`, §5), and `artidir/waiting` for an app, whose
request for the list the user may grant there, while it forwards
`arti_waiting` and sends `changed` and `stale` for the list (§4, §5),
and `artidir/offer` while it takes what a guest offers and its toolbar
sends it, at the user's click, to an app that takes text (`offer`, §5).
A device's window may list `artidir/folders` and `artidir/offer` too,
and, for an app, `artidir/folder-open` while it opens the file in a view
of its own, and `artidir/folder-edit` while its user may also edit there:
the device's record lets it write documents in the source of a folder
bound to the app.
It lists `artidir/databases` for an app whose manifest names a database
([`format.md` §3.11](format.md#311-databases)), while its core runs
`arti_query` (§4), as a device's window may, whose core is the machine's.
It lists `artidir/download`, for an app or a page, while it answers
`ui/download-file` (§6).
It lists `artidir/send` for an app whose manifest asks for a key
([`format.md` §3.9](format.md#39-keys)), while it sends `arti_send` with
`artidir-keys` (§4), and never for a guest of the past (§9).
A guest a device opens holds no list and no key, so a host on a device
lists neither `artidir/waiting` nor `artidir/send`. A host that lists
`artidir/folders` without `artidir/folder-open` refuses that form of
`arti_open` with `unsupported`. Other MCP Apps hosts list none of these,
because the extension is implemented by the desktop host, not by
`artidir mcp`; guests MUST feature-detect it, and the guest client finds a
feature under `hostCapabilities.extensions` or
`hostCapabilities.experimental`. The desktop host's other capabilities are
`openLinks` and `serverTools`; its `hostContext` also carries
`deviceCapabilities` (`touch` false, `hover` true).

For a standalone page, which has no `data/`, InitialState is
`{ "app": <the page's Ref>, "writable": false, "files": [], "truncated": false }`,
and its tools run under the page's own capability: reading the page.

`InitialState`:

```jsonc
{
  "app": "main:apps/tasks",        // Ref of the app folder
  "writable": true,                // false while the manifest is ignored
  "proposes": true,                // present when every save and remove waits for the user
  "files": [                       // the files in data/, at most ListPageMax
    { "file": "data/board.json", "revision": "sha256:…", "state": "valid", "writable": true }
  ],
  "truncated": false,              // true when data/ holds more; list with arti_list
  "folders": [                     // the manifest's folder requests; absent when it asks for none
    { "name": "notes", "granted": true, "writable": true }
  ],
  "databases": [                   // the databases the manifest names; absent when it names none
    { "name": "readings", "granted": true }
  ],
  "catalog": [                     // the lists the manifest asks for; absent when it asks for none
    { "name": "waiting", "granted": false }
  ],
  "keys": [                        // the manifest's key requests; absent when it asks for none
    { "name": "summaries", "granted": true }
  ]
}
```

- InitialState carries **no file content**; the guest reads what it needs
  with `arti_read`. MCP Apps hosts differ on whether a tool result's
  `structuredContent` reaches the model — ChatGPT and VS Code pass it on — so
  user data stays out of it. The MCP host's `app_*` tools return this same
  object ([`mcp.md` §4](mcp.md#4-mcp-apps-resources)).
- A file's `writable` is false when the guest may read but not save it: its
  mapped schema is unavailable, or the app as a whole is read-only. A save
  a named agent may only propose is one the guest may make: it is kept as
  a proposal ([`mcp.md` §2](mcp.md#2-grants)). `proposes` is `true`, and
  present only, where the app is writable and its caller may only propose
  a write in its `data/`: the guest knows before its first save that its
  saves and removes wait for the user, and says so where it would say a
  change was made.
- A folder's `writable` is `true`, and present only, where the user let the
  app write there as well
  ([`capabilities.md` §4](capabilities.md#4-app-contracts)).
- A file that cannot be read has the state `unreadable` and no `revision`;
  one above `ReadMaxBytes` is `too_large` with its revision. Both hosts get
  this object from `app.state` ([`api.md` §3](api.md#3-methods)).
- `files` walks `data/` breadth first, never through a symlink, and stops
  at `ListPageMax` files, `ScanMaxDepth` folders deep, or `ScanMaxEntries`
  entries listed ([`limits.md`](limits.md)); `truncated` says it stopped
  before the end.
- `folders` names each request of the manifest
  ([`format.md` §3.3](format.md#33-folders)), in name order, and whether
  the user bound a folder to it, and, in a guest a device opens, the
  device reads that folder
  ([`capabilities.md` §4](capabilities.md#4-app-contracts)). It never says
  which folder. In an MCP Apps host every request is `granted: false`.
- `databases` names each database request of the manifest
  ([`format.md` §3.11](format.md#311-databases)), in name order, and
  whether the page may query it: one of the app's own always, whether or
  not its file is there yet, and another program's once the user chose the
  file, and, in a guest a device opens, the device reads it. It never says
  which file. In an MCP Apps host every request is `granted: false`.
- `catalog` names each list the manifest asks its page may read
  ([`format.md` §3.6](format.md#36-lists-a-page-may-be-given)), and
  whether the user gave it to the app, judged for the folder now at the
  app's Ref
  ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
  In an MCP Apps host, and in a guest a device opens, every list is
  `granted: false`.
- `keys` names each key request of the manifest
  ([`format.md` §3.9](format.md#39-keys)), in name order, and whether
  the user bound one of their keys to it, for the folder now at the
  app's Ref. It never says which key: the page never learns the user's
  name for it. A request sends with the key only while the user's
  consent to the app's hosts holds too. In an MCP Apps host, and in a
  guest a device opens, every request is `granted: false`.

## 3. Host context changes

`ui/notifications/host-context-changed` carries a partial `hostContext`
whenever the theme, style tokens, or container size change: the desktop
host sends `theme` and `styles` when the guest's web view changes
appearance or the user's accent changes, and `containerDimensions` once a
resize settles. Appearance is stated by the host, never negotiated; a guest
follows it or ignores it.

## 4. Tools

Guests call data operations with `tools/call`. The names are the same as the
MCP host's tools, so a guest behaves identically in both hosts. Every call
names its `app` — the Ref from InitialState — so that a stateless server
knows which contract applies.

| Tool | Arguments | Result `structuredContent` | Op |
|---|---|---|---|
| `arti_read` | `{ app, file, pointer? }` | `{ file, content, encoding, revision, state }` | `read` |
| `arti_read_many` | `{ app, files \| glob, cursor? }` | `{ files: [{ file, content, encoding, revision, state } or { file, error, detail? }], truncated, cursor? }` | `read`, for each file |
| `arti_save` | `{ app, file, data \| text \| base64, baseRevision }` | `{ file, revision }` | `write`, or `create` when the file is absent and `baseRevision` is `null`; `file` must lie under `data/` |
| `arti_delete` | `{ app, file, baseRevision }` | `{ file }` | `delete`; `file` must lie under `data/`; the bytes stay in history ([`refs-and-storage.md` §5.5](refs-and-storage.md#55-delete)) |
| `arti_list` | `{ app, glob? }` | `{ entries: [{ file, kind, size, modified }], truncated }`: what `glob` matches in the app folder, every file and folder without one, breadth first, at most `ListPageMax`, `ScanMaxDepth` folders deep, and `ScanMaxEntries` entries listed; `truncated` says it stopped before the end | `list`, within the app folder |
| `arti_open` | `{ app, file }` or `{ app, ref }` | `{ ref }`: the Ref the desktop host opens | `open`; the desktop shell opens it in a tab. Other hosts return `unsupported`. |
| `arti_log` | `{ app, level, message, source?, line? }` | `{}` | `read`; records one diagnostic for the app ([`refs-and-storage.md` §9](refs-and-storage.md#9-diagnostics)). The injected reporter uses it where notifications are dropped (§5); untrusted text. |
| `arti_waiting` | `{ app }` | `{ apps, truncated }`: what waits for the user in each app of `main:apps`, as `catalog.waiting` gives it to a window ([`api.md` §3](api.md#3-methods)), without `answer.by` | `read`, of a list the user gave the app; the desktop host alone, for a guest it opens |
| `arti_query` | `{ app, database, sql, params? }` | `{ database, columns, rows, truncated }` | `query`, of a database the app's manifest names; a guest's alone, one the desktop shell or a device opened |
| `arti_send` | `{ app, key, method, path, headers?, body? }` | `{ status, type, body }` or `{ status, type, base64 }`: the service's answer | none of the core's: a key the user bound to the app's request `key`; the desktop host alone, for a guest it opens, which sends it with `artidir-keys` |

- **The list.** `arti_waiting` answers only a guest whose app's valid
  manifest asks for the list in `catalog`
  ([`format.md` §3.6](format.md#36-lists-a-page-may-be-given)) and to
  whose app the user gave it on this machine
  ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
  The core reads the app's contract at each call, so a list taken back,
  a manifest that stops asking for it, a `main` that is not the
  folder the list was given for, a folder at the app's Ref other than
  the one the guest was opened from, and an entry a link takes out of
  the app's folder or into its `data/` each refuse the next call; anything else is refused with `forbidden` and
  `detail: "not_granted"`, as is a guest a device opens. The core reads
  the list as it reads it for a window, under `read` and `list` on
  `main:apps`, which it holds for that call alone, in place of the
  guest's own: an app folder that leads out of `main:apps` is left out,
  even into a folder bound to the guest, though a window lists it, and
  no other tool reaches what the list was read from. A waiting file that
  leads out of its app's `data/` is read as a window reads it: its app is
  listed, with its Refs and `waiting.state: "unreadable"`, and nothing
  where the file leads is read. Nothing is read
  from history, so no item carries `answer.by`. `mayAnswer` says what the
  guest's own grants allow: an answer in its own app's outbox, and none
  elsewhere. The guest gives no answer through it: it saves one in its
  own `data/`, as any page does, and the user answers in a window, or in
  the page of the app that asks. It opens an app the list names with
  `arti_open { ref }` under its own `open`, which covers its own source:
  a guest whose app is in `main` opens any app of `main:apps`, and one
  elsewhere none of them; the list adds no `open`. `truncated` says the
  list holds less than what waits; the Refs it gives name files the
  guest cannot read.
  The MCP host lists no such tool, and the core answers `unsupported` to
  the `mcp` principal, whatever its arguments
  ([`mcp.md` §4](mcp.md#4-mcp-apps-resources)).
- **A request with a key.** `arti_send` sends one request to the host
  of the app's key request `key`
  ([`format.md` §3.9](format.md#39-keys)), with the key the user bound
  to it, and gives the page the service's answer, never the key nor the
  user's name for it
  ([decision 53](../docs/decisions.md#53-keys)):
  the program withholds an answer that holds the key's own text, and
  not one that holds it in another form
  ([`format.md` §3.9](format.md#39-keys)).
  The desktop host sends it, and the core carries no request: `tool.call`
  answers `arti_send` with `unsupported`, to a guest and to the `mcp`
  principal alike, whatever its arguments. For each call of a guest it opened, the host asks the core,
  as the shell, `guest.key { instance, name: key }`
  ([`api.md` §3](api.md#3-methods)), which reads the app's contract
  again. On any error from `guest.key` it answers the guest and starts
  nothing: `forbidden` with `detail: "not_granted"` for any `forbidden`
  but a guest of the past's, which keeps its `detail: "past"` and which
  the host answers so without asking (§9), and any other error with its
  own reason. With the core's answer, it starts
  `artidir-keys send <key> <method> <path> --host <host> --for <app>
  --json`. It takes `method`, `path`, `headers`, and `body` from the
  call, beside `key` and `app`, and ignores any other member. It passes
  the user's name for the key, the host, and the app's Ref
  the core gave, one `--header 'Name: value'` for each member of
  `headers`, and `body`, a string, as its UTF-8 bytes on standard input
  (nothing without one), and waits for it to end. It refuses, with
  `invalid_params` and before it asks the core, a `method` that is not
  `GET`, `POST`, `PUT`, `PATCH`, or `DELETE`, a `path` that does not
  begin with `/`, and a header whose name is not an HTTP token or whose
  value is not a string of visible ASCII and spaces; the program
  checks the rest
  ([`keys/README.md`](../keys/README.md#send)). Exits 0 and 4 are the
  service's answer, a status that is not 2xx among them, and give the
  `{ status, type, body }` or `{ status, type, base64 }` the program
  prints, as the result; exit 1 is `forbidden`, 2 `invalid_params`, and
  3 `unavailable`, each with `detail`, the program's code, which says
  whether the request may have reached the service, as the program's
  table has it, so the page knows before it sends one again. The guest
  gets that code alone: never the program's message nor its standard
  error, which may name the user's key. The
  host runs these one at a time for each guest, in the order it called.
  A request the program has begun runs to its end: taking the key or
  the consent back, or closing the guest, stops every request not yet
  begun, and the answer of one begun reaches no guest that closed.
  An MCP Apps host lists no such tool, and a
  guest a device opens holds no key
  ([`mcp.md` §4](mcp.md#4-mcp-apps-resources)).
- `file` is a rel relative to the app folder — `data/board.json`,
  `assets/logo.png`; the core resolves it to a Ref and checks the capability.
  A guest never sees native paths. Prefer `file` to `ref` in `arti_open`:
  source ids other than `main` differ between machines.
- **The folder form.** With `folder: <name>`, a request of the app's
  manifest ([`format.md` §3.3](format.md#33-folders)), `file` is a rel
  relative to the folder the user bound to that name, and results carry
  `folder` back beside `file`:

  | Tool | Folder form | Result |
  |---|---|---|
  | `arti_read` | `{ app, folder, file, pointer? }` | as above, with `folder` |
  | `arti_read_many` | `{ app, folder, files, cursor? }` — named files only; `glob` is refused with `unsupported` | as above, each file with `folder` |
  | `arti_list` | `{ app, folder, dir?, cursor? }` — the entries of one folder, the bound folder itself without `dir`, sorted by name, at most `ListPageMax` a call | `{ folder, entries: [{ file, kind, size?, modified? }], truncated, cursor? }`, each `file` relative to the bound folder |
  | `arti_save` | `{ app, folder, file, data \| text \| base64, baseRevision }`, where the user let the app write there; else `forbidden` | `{ folder, file, revision }` |
  | `arti_delete` | `{ app, folder, file, baseRevision }`, the same | `{ folder, file }` |
  | `arti_open` | `{ app, folder, file }` — a file, never a folder, and never a page: an HTML file, by its name or by its link's target, which would run as a guest. Both are `unsupported`; `ref` is refused with `invalid_params`. The op checked is `read`, as the binding grants it, and the file's resolved target must be one the guest may read | `{ folder, file }`, with no Ref: the desktop host asks the core, as the shell, for the file's Ref in the instance (`guest.folder`, [`api.md` §3](api.md#3-methods)) and opens it in a tab as a click in the sidebar would, in its viewer's first mode; a device's window takes the Ref from the folder its contract names for the request, and reads the file as the device ([decision 38](../docs/decisions.md#38-app-folders)) |

  The core resolves the name from the bindings the instance was opened
  with ([`capabilities.md` §4](capabilities.md#4-app-contracts)); a name
  with no binding is `forbidden`, and so is a write
  [`capabilities.md` §4](capabilities.md#4-app-contracts) keeps from it. A
  save makes a file and never a folder: one in a folder that is not there
  is `not_found`. An error names the request as `folder`
  and never carries a Ref. A bound folder may hold far more than an app
  does, so this form never walks a tree: it lists one folder a call and
  reads the files it is given; `truncated` says the folder holds more,
  which `cursor` continues up to `ScanMaxEntries` entries. `state` is `valid` or `invalid_json`,
  or `schema_mismatch` for a file in the `data/` of an app whose schema,
  or whose shape for it, it breaks. Only the desktop host binds folders, and a device's window reads the ones it holds ([`capabilities.md` §4](capabilities.md#4-app-contracts)): for the `mcp` principal
  the folder form is `unsupported`.
- **A database.** `arti_query` runs one statement on the database of the
  request `database` ([`format.md` §3.11](format.md#311-databases)), in a
  program of its own ([`query/README.md`](../query/README.md)).
  - The statement only reads. More than one, or one that writes, attaches,
    sets or reads a pragma, or loads an extension, is `invalid_params` with
    `detail: "not_a_read"`; one SQLite refuses is `invalid_params` with
    `detail: "sql"`, SQLite's own words in `message`. `params`, at most
    `QueryParamsMax` strings, numbers, and nulls, binds in order.
  - `columns` holds the names in order, and each of `rows` is an array in
    that order. An integer past 2^53 − 1 either way is a string, a blob is
    `{ "base64": "…" }`, and an infinity is `null`.
  - It stops at `QueryRowsMax` rows, or before the answer would pass
    `QueryResultMaxBytes`, and says `truncated: true`. There is no cursor:
    a page asks for the next rows with `ORDER BY` and `LIMIT`.
  - A request with no database is `forbidden`, and one whose file is not
    there `not_found`. Anything else that keeps a database from answering
    is `unavailable`, with a `detail`: `timed_out`, past `QueryMaxMs`;
    `locked`, held by its program past `QueryBusyMs`; `needs_recovery`, its
    program's last write cut short, which only a writer can mend; `denied`,
    a file, or a folder SQLite keeps its index in, that the system refuses;
    `not_a_database`; and `replaced`, a file that changed places as it was
    read.
  - The host asks the core for a guest's queries one at a time, in order,
    and two of them may see two states of the database.
  - An error names the request as `database`, and never carries a Ref.
  - For the `mcp` principal, and in a core whose host has no
    `artidir-query`, it is `unsupported`.
- `content` is the file's JSON value when `encoding` is `json` (every `.json`
  file that is JSON; one that is not reads as text or base64 with `state`
  `invalid_json`), a UTF-8 string when `utf8`, and base64 when `base64`. The JSON value
  is the file's exact text, so key order and number literals survive.
  `pointer` (RFC 6901) returns only that part of a JSON file; `revision` is
  still the whole file's.
- In the desktop app on macOS, and in the window of a device that reaches
  it, `arti_read` brings a file the system keeps
  in the cloud and answers once it is here, or `unavailable` with `detail:
  "not_downloaded"` when it did not come in time; `arti_read_many` brings
  none ([`refs-and-storage.md` §3](refs-and-storage.md#3-secure-resolution)).
- `arti_read_many` reads several files in one call: the
  rels in `files` (at most `ReadManyMaxFiles`), in that order, or the files
  that `glob` matches in the app folder, sorted by rel; the glob walks the
  folder as `arti_list` does, within `ScanMaxDepth` and `ScanMaxEntries`,
  and `truncated` says when the walk stopped early. Each result carries
  its own revision, or an `error` reason (`not_found`, `forbidden`,
  `too_large`, `unavailable`), with `detail` `not_downloaded` for a file whose
  content is not on this machine and `gone` for one of the past that history
  no longer holds, so one missing file never fails the call; a file larger
  than the whole budget is `too_large` (read it with `arti_read`). It stops
  before the content would pass `ReadManyMaxBytes` (`MCPReadMaxBytes` for
  `mcp`), sets `truncated`, and returns a `cursor`; the same call with that
  `cursor` continues where it stopped.
- `data` is written as its exact JSON text, re-indented
  ([`refs-and-storage.md` §5.4](refs-and-storage.md#54-json-values-from-tools));
  use it for `.json` files. `text` writes a UTF-8 string and `base64` writes
  bytes, for any other file in `data/`.
- **The core runs every tool** through `tool.call`
  ([`api.md` §3](api.md#3-methods)). The desktop host forwards a guest's
  call under that instance's principal and refuses, with `forbidden`, an
  `app` that is not the instance's own; it refuses an `arti_send` that
  names another app so too, before it asks the core anything. The MCP
  host runs the same
  tool under the `mcp` principal: same code, different authority
  ([`mcp.md` §6](mcp.md#6-security)).
- Errors return a tool result with `isError: true` and
  `structuredContent: { reason, current? }`, where `reason` is a
  [`api.md` §5](api.md#5-errors) value. `conflict` includes the current
  `{ content, revision }` so the guest can rebase or show a choice,
  `content` in the form the save used: the JSON value for `data` (the
  file's exact text), a string for `text`, base64 for `base64` — absent
  when the file cannot take that form. Both hosts pass the core's whole
  error `data` as the core's exact text, so `pointer`, `limit`, and the
  like arrive too. The desktop host's tool results carry `content: []`: the
  value is `structuredContent`.
- **A save is acknowledged only by a successful result carrying the new
  revision.** Conflict, validation, and I/O errors preserve the guest's dirty
  candidate; a guest MUST NOT treat an error as success.
- A guest that shows per-save status tracks its latest desired state per file
  and clears the status only when a returned revision corresponds to that
  state. An older result must not replace a newer local candidate.

## 5. artidir extensions

Implemented by artidir's own windows, the desktop app's and a device's (§2),
and by no MCP Apps host. The notifications a host sends are invalidations
(invariant I6): they carry no content.

| Message | Direction | Params | Meaning |
|---|---|---|---|
| `notifications/artidir/changed` | host → guest | `{ file, revision }` or `{ dir }`, each with `folder` for a bound folder; or `{ catalog }`; or `{ database }` | A file or folder under the app's `data/`, or in a folder bound to one of its requests, changed on disk and the guest is clean; or, with `catalog`, the list of that name the user gave the app may have changed; or, with `database`, the database of that request. The guest re-reads the file with `arti_read`, re-lists the folder, or calls `arti_waiting` or `arti_query` again. |
| `notifications/artidir/stale` | host → guest | `{ file, revision }` or `{ dir }`, or `{ catalog }`, or `{ database }` | Same, but the guest reported dirty; the shell shows a "changed on disk" bar, though not for a list or a database. |
| `notifications/artidir/dirty` | guest → host | `{ dirty: boolean }` | The guest has unsaved input. The desktop host blocks close and quit while any instance is dirty. |
| `notifications/artidir/showing` | guest → host | `{ folder, file }`, or `{}` | The file of a bound folder the guest shows, or none. The desktop host checks it as the folder form of `arti_open` does (§4), as the instance, and while it holds offers to edit it: a pencil in the toolbar of the app's tab, named for the file the shell resolved, and Switch to Edit (⌘E). The user's click checks it again, asks for its Ref (`guest.folder`), and opens it in a tab in Edit. Only a file with an Edit mode is offered, and, in a device's window, one its record may let it write; one refused offers nothing; the offer ends with the instance ([decision 38](../docs/decisions.md#38-app-folders)). The file so opened keeps the app beside it, in a column at its leading edge, while both tabs are open; another file the guest says it shows takes the tab's place in Read, the file before closing as its tab would, saved first and behind the dirty guard, and none, after a file, shows the app's own tab ([decision 38](../docs/decisions.md#38-app-folders)). |
| `notifications/artidir/offer` | guest → host | `{ text }`, or `{}` | The text the guest offers the user to send to an app that takes text ([`format.md` §3.8](format.md#38-what-an-app-takes)) — the user's selection, the line under the pointer, a link — or none. It answers nothing and sends nothing: the guest learns neither which apps take text nor whether the user sent it. The host keeps the newest offer of each instance: an offer only replaces the text the one Send button holds, and none opens a sheet, a list, or anything else by itself. It takes a text that `inbox.send` would refuse as too large or as not text ([`api.md` §3](api.md#3-methods)) as `{}`. While an offer holds, the host shows Send in the toolbar of the app's tab, its own button, which no word of the guest names; the user's click lists the apps that take text, without the app that offers, and shows the app it goes to, the hosts the user consented to for that app, saying that it could send this text to them, and the whole text as text, by the rule of [`cli.md` §2](cli.md#2-reports), which makes every invisible or direction-changing code point it holds visible but a selector, a joiner, or a flag's tags where it means something, or declines the offer where it cannot; it sends with `inbox.send` the text the sheet showed, taken at the click, never asking the guest again, so no later offer changes what the user saw. The text is untrusted. The offer ends with the instance ([decision 52](../docs/decisions.md#52-sending-between-apps)). |
| `notifications/artidir/log` | guest → host | `{ level, message, source?, line? }` | Sent by the reporter inside the injected client ([`rendering.md` §2](rendering.md#2-host-injections)), or by the guest itself; accepted before and after the handshake, so a guest that fails while loading is still heard. The host forwards it as `diagnostics.report`, at most `DiagnosticsRateMax` per minute per instance; the rest are dropped. Untrusted text. |

- `file` and `dir` are rels relative to the app folder, as in §4. `revision`
  is the file's revision once the change settled, or `null` when the file
  is gone or its revision cannot be read; the guest's `arti_read` says which.
- With `folder`, a request's name, `file` and `dir` are rels below the
  folder bound to it, as in the folder form of §4, and `dir` is `""` for
  the bound folder itself. The host watches a bound folder and the folders
  below it down to `BoundWatchMaxDepth` levels, at most
  `BoundWatchMaxFolders` of them ([`limits.md`](limits.md)): a bound folder
  may hold a whole library, so past either a change is not announced, and
  a guest that shows what lies deeper lists it again when the user asks.
  The injected client gives these to the handle's own handlers and never
  to `onChange` and `onStale` of the app's data (§8). A dirty guest is
  sent `stale` for a bound folder as for its own data, but the shell shows
  no "changed on disk" bar for it: of all a folder may hold, the page
  alone knows which file the user is typing in.
- With `catalog`, `"waiting"`, nothing else is said: the host watches
  the Refs `catalog.waiting` gives, as a window keeps its own list
  current ([`events.md` §4](events.md#4-consumers)), and sends one
  `{ catalog: "waiting" }` after any of them changes, to each guest of an
  app the user gave the list, while it holds it. The injected client
  gives it to the list's own handler and never to `onChange` and
  `onStale` of the app's data (§8).
- With `database`, a request's name, nothing else is said: the host
  watches the database's file and its write-ahead log, where a commit lands
  first, and sends one `{ database }` for all that changes in them within
  `QueryChangedMinMs`. For a database of the app's own it is sent in
  place of `file`, and a change of its `-shm` or `-journal`, which reading
  it can make, is not told. The database layer gives it to the handle's own
  handlers, and the client never to `onChange` and `onStale` of the app's data (§8).
  SQLite may make an empty log again as a statement reads a database no
  program holds open, so a guest may hear of one change that changed
  nothing.
- A change is announced only after the host sent `tool-result`; InitialState
  already holds what changed before it. A guest does not hear of its own
  saves that succeed, within the bound
  [`events.md` §3](events.md#3-self-write-echo) gives; a change another
  instance or the shell made arrives like any other.
- A guest that was sent `stale` and then reports clean is sent `changed` for
  each file and folder it was told of, once each: it holds nothing to lose,
  and what it shows is older than the disk.

In an MCP Apps host, `changed` and `stale` never arrive (the guest can
re-read with `arti_read`), and `dirty`, `offer`, and `log` are dropped: hosts built on
the MCP Apps SDK ignore notifications nothing handles. There the injected
reporter sends its entries through the `arti_log` tool instead (§4).

## 6. Other MCP Apps requests in the desktop host

| Request | Desktop host behavior |
|---|---|
| `ui/open-link` | Shows the full URL in a native confirmation; opens the default browser only on explicit user action. Only `http` and `https` URLs are offered; any other is refused unasked (`-32000`, "Invalid URL"), and a declined one returns `-32000`, "Link opening denied by user". Cancel is the default button, so Return typed into the guest never confirms; one question per guest at a time, and another link meanwhile is declined. |
| `ui/download-file` | Asks the user where to keep one file the guest made, right after their action in the guest, and writes it there ([`rendering.md` §1](rendering.md#1-guest-container)). `contents` holds one embedded `resource`, with a `uri` and either `text` or `blob` (base64); the last part of the `uri`'s path, on one line and with no leading dot, is the name the panel offers. Anything else — a `resource_link`, which the host would have to fetch, or two files — is `invalid_params` (`-32602`), unasked. The result is `{}` once the file is written, and `{ "isError": true }` when the user cancelled, had not just acted, was already asked for that action, or the write failed, which the window says; it never names the place. |
| `ui/request-display-mode` | `fullscreen` puts the guest's window in full screen and `inline` takes it out; `pip` is refused with the actual mode returned. |
| `ui/message`, `ui/update-model-context` | No model exists in the desktop host: returns error `-32601`. Guests feature-detect. |
| `resources/read` | Refused (`-32601`); guests use `arti_read`. |
| `ui/notifications/size-changed` | Recorded; the pane keeps its layout size. |

## 7. Lifecycle

- Before the host destroys an instance that completed its handshake — when
  its tab closes or the desktop app quits, for one — it sends the
  `ui/resource-teardown` request and waits up to 500 ms for its result, so
  the guest can flush; unsaved input stays the guest's responsibility and
  the dirty guard runs first. A guest whose unsaved input the user chose
  to discard ends without the request, which would save it.
- **The dirty guard** comes before a tab, a window, or the app closes, and
  before a running guest reloads: a native question listing the guests
  that reported `dirty`, with Save All, Discard, and Cancel. Save All sends
  each the `ui/resource-teardown` request and goes on once every one
  reports clean; if one does not, the question comes again without Save
  All.
- In each window, two recent instances stay mounted besides the visible one
  (`GuestInstancesMounted`); older ones are torn down and re-created on return.
- Rebuilding a frame discards the guest's in-memory state, so a clean-only
  rule applies to every automatic rebuild: a guest that reported `dirty` is
  never torn down to keep the budget.
- A guest whose web content process hangs or crashes is shown as such with
  Reload; the shell and other guests are unaffected. A hang is WebKit's own
  finding — an event it sent went unanswered — so nothing polls a guest.
- After the core helper restarts, every guest gets a new instance
  (`guest.open`) and keeps its frame when the new contract equals the old
  one or it holds unsaved input, which keeps its old contract until saved
  or discarded ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes));
  a clean guest under a changed contract is rebuilt.

## 8. The guest client

[`kit/`](../kit/README.md) provides `@artidir/client`, a dependency-free
client that implements this file, adds `app` from InitialState to every
call, and remembers each file's revision so a save passes the right base.
Both hosts inject it into every guest as `window.artidir`
([`rendering.md` §2](rendering.md#2-host-injections)); it opens its session
on first use ([decision 25](../docs/decisions.md#25-guest-client)).
Where its configuration names `BridgeInFlightMax`, as the desktop host's
does, it sends no more requests than that before an answer, holds the rest
in order, and sends again a request answered with `busy` (`-32020`), which
the host refused before it ran anything: so a page's calls wait, and none
fails for being one too many. It puts a request's values in JSON
before it holds the request, with U+FFFD for half of a surrogate pair,
which the host would drop unanswered (§1).
It answers `ui/resource-teardown` once every handler the guest gave
`onTeardown` has settled — at once when there is none — so a guest flushes
what it holds before its instance ends (§7).
`artidir.folder(name)` is a handle on the folder bound to a request (§4):
it reads, lists, opens, and says which file it shows (`show`, sent as
`showing`), and saves and removes under revisions of its own, which a read
of one whole file and a save give and `readMany` does not; it has
`onChange` and `onStale` of its own, and refuses a call itself, with `unsupported`, in a
host that does not list `artidir/folders`, and `open` in one that does not
list `artidir/folder-open` — so no host ever reads or opens the
app's own file in a bound folder's place; `show` sends nothing where the
host does not list `artidir/folder-edit`.
`artidir.outbox()` is a handle on the outbox, the receipts, and the
waiting file the app's manifest names
([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)),
or `null` when it names no outbox. It adds no tool and asks for no op:
it creates what the page asks or answers with `arti_save` and a
`baseRevision` of `null`, naming an answer by its item and digest as
`format.md` §3.5 does, with a SHA-256 of its own, since an opaque origin
may lack the browser's; reads the two files with `arti_read`, again on
each `changed` or `stale` that names them (§5); and removes with
`arti_delete`, under the revision it holds or reads with
`arti_read_many`, each outbox file whose receipt is settled, one call at
a time. So the core refuses it what it refuses the page: in an MCP Apps
host, for an app that only a window answers, an answer's create and
delete meet `forbidden` (`detail: "window"`).
`artidir.waiting(handler?)` reads the list the user gave the app with
`arti_waiting` (§4), refuses itself, with `unsupported`, in a host that
does not list `artidir/waiting`, and gives each `changed` and `stale`
that names the list to its handlers alone, which read it again.
`artidir.open({ ref })` is the `{ app, ref }` form of `arti_open`.
`artidir.offer(text)` sends `offer` with the text as a string, and `{}`
when it is given none, where the host lists `artidir/offer`, and nothing
elsewhere; it answers nothing, and counts no bytes, since the host bounds
the text.
`artidir.send(key, request)` calls `arti_send` with `key` and those of
the `method`, `path`, `headers`, and `body` of `request` that it holds,
and no other member (§4), refuses itself, with `invalid_params` and before it asks
anything, a `key` that is not a string, and, with `unsupported`, in a
host that does not list
`artidir/send`, and resolves to the service's answer as the host gives
it, or rejects with the host's `{ reason, detail }`.
The storage layer, a script of its own that hosts inject after the client
into an entry that uses web storage
([`rendering.md` §2](rendering.md#2-host-injections)), works through
the client's public calls alone: it opens the session at load, saves each
key with `saveText` and removes it with `remove`, reads with `read` and
`readMany`, hears `changed` and `stale` through `onChange` and `onStale`,
saves what is pending through `onTeardown`, and holds the dirty flag with
the page — set while either holds what is not saved
([`format.md` §3.7](format.md#37-web-storage)).
The download layer, one more script of its own
([`rendering.md` §2](rendering.md#2-host-injections)), works the same way:
`supports` says whether the host lists `artidir/download`, and
`artidir.request(method, params)`, which sends a request of the dialect the
client has no method for and gives the host's own result or error, sends
`ui/download-file`.
The database layer, a third
([`rendering.md` §2](rendering.md#2-host-injections)), adds
`artidir.database(name)`, a handle on the database of a request (§4):
`query(sql, params)` calls `arti_query`, one at a time in the order the
page asked, across every handle; it has `onChange` and `onStale` of its
own, and refuses a call itself, with `unsupported`, in a host that does not
list `artidir/databases`. The host places this layer only where the entry's
text holds `database`, so an app built with a bundler keeps that word in the
page it ships.
The client is also built as an ES module for apps built with a bundler, and
no registry holds it ([`kit/client.md`](../kit/client.md#as-a-module)); the
module uses the injected client when a host provides one, so a view never
opens two sessions. Guests MAY instead use the MCP Apps SDK's `App` class
from `@modelcontextprotocol/ext-apps`, since the dialect is the same; they
then pass `app` themselves and leave `window.artidir` unused.

## 9. A guest of the past

A window opens an app, or a page, as it was at a moment with
`guest.open {ref, at}`, and builds its InitialState with
`app.state {ref, at}`
([`refs-and-storage.md` §8](refs-and-storage.md#8-history)). Its tools
read that moment, and the core refuses it every other tool and every
other method with `forbidden`, `detail: "past"`. Its InitialState is not
writable, so the client and the storage layer save nothing. What the
window does for it:

- **Its chrome says so.** Outside the guest's frame, wherever the guest
  shows, the window says that this is the past and which moment —
  `past.at`, in the user's time zone — and offers the app as it is now.
  The page cannot say it: it is the page of that moment. `past.reach` is
  the moment the source is shown no further back than, and the window
  offers no moment before it.
- **It sends no change.** It lists `artidir/folders` alone in
  `hostCapabilities.experimental`, for an app whose manifest asks for
  folders: never `artidir/live`, `artidir/dirty`, `artidir/folder-open`,
  `artidir/folder-edit`, `artidir/databases`, `artidir/waiting`,
  `artidir/offer`,
  `artidir/send`, or `artidir/download`. It
  subscribes to no watch for it, and sends it no `changed` and no `stale`
  (§5).
- **It does nothing the guest asks of it beyond a read.** It refuses
  `ui/open-link` unasked (`-32000`, "Invalid URL") and `ui/download-file`
  (`-32601`); drops
  `notifications/artidir/dirty`, `showing`, `offer`, and `log`, so no
  dirty guard asks about it, nothing it reports is kept, and Send never
  shows for it, in a device's window as in the desktop's: the text of a
  page the user may have replaced since would be sent as of now;
  answers its `arti_send` with `forbidden`, `detail: "past"`, without
  asking `guest.key`, which the core refuses for its instance so too, so
  no key the user bound is spent for that page; and offers no answer to
  what waits through it.
- After the core helper restarts, it opens the guest again with the same
  `at` (§7).
