# The guest client

`window.artidir` is the client through which an app's page reads its own
folder and saves into its `data/`. Both hosts inject it into every app —
the artidir desktop app, and `artidir mcp` for an MCP Apps host such as a
chat client — before any script of the page runs, so an app carries no copy
of it and imports nothing
([decision 25](../docs/decisions.md#25-guest-client),
[`spec/rendering.md` §2](../spec/rendering.md#2-host-injections)). A file
opened outside artidir has no host, and no `window.artidir`.

The client speaks the bridge, [`spec/bridge.md`](../spec/bridge.md), which
wins where this file differs. It opens its session with the host on first
use, names the app in every call, and remembers each file's revision, so a
save passes the right base. It grants nothing: the host holds every call to
the app's contract, under which the app reads its own folder, and each
folder the user chose for it, and writes only in its `data/`, and in a
folder the user let it write in
([`spec/format.md` §2](../spec/format.md#2-what-an-app-may-do)).

A `file` in any call is a rel from the app folder — `data/board.json`,
`assets/logo.png` — never a URL or an absolute path
([`spec/format.md` §5](../spec/format.md#5-portable-relative-paths)).

## At a glance

```js
await artidir.connect();                        // optional: open the session now; resolves to InitialState
const board = await artidir.read("data/board.json");  // { content, revision, state }; adds `app` itself
const first = await artidir.read("data/board.json", { pointer: "/columns/0" });  // one part of a JSON file
const notes = await artidir.readMany({ glob: "data/notes/*.md" });  // many files, one round trip
artidir.state;                                  // InitialState: { app, writable, proposes?, files, truncated }
artidir.theme;                                  // "light" | "dark", tokens applied to :root
artidir.host;                                   // "desktop" | "mcp" | "module": who injected it
artidir.bridge;                                 // 2, the bridge version
artidir.supports("artidir/live");               // true where onChange and onStale can fire
artidir.onChange((file) => reload(file));       // artidir/live, when the host supports it: re-read
artidir.onStale((file) => showChangedOnDisk());  // the same while dirty; `file` may name a folder
artidir.onTeardown(() => saveNow());            // the host is about to end the view: flush first
await artidir.save("data/board.json", next);    // base revision tracked; rejects on conflict with { current: { revision, content } }, content the value
await artidir.saveText("data/notes/today.md", "# Today\n");   // any non-JSON file in data/
await artidir.remove("data/notes/old.md");      // delete, with the revision it read
await artidir.list("attachments/**");
const box = await artidir.outbox();             // the outbox the manifest names, or null
const id = await box.ask("message", { text });  // one file in it, created once: resolves to its id
await box.answer(item, { allow: true });        // an item that waits: its id, or false when answered
box.onReceipts((receipts) => show(receipts));   // what became of each: now, and on each change
box.onWaiting((items) => show(items));          // what the agents wait for: now, and on each change
const all = await artidir.waiting((list) => show(list));  // artidir/waiting: what waits in every app, once the user gives it
const labs = artidir.folder("labs");            // a folder the user chose for the manifest's request "labs"
await labs.granted();                           // true once the user chose it, in the desktop app
await labs.list("tasks/data");                  // one folder's entries; without an argument, the folder itself
await labs.read("tasks/data/board.json");       // a rel below the chosen folder
await labs.readMany(["a/status.json", "b/status.json"]);  // named files, one round trip
labs.onChange((file) => reload(file));          // artidir/live: a file in it changed on disk
const notes = artidir.folder("notes");          // one whose request asks to write
await notes.writable();                         // true once the user let the app write there too
await notes.saveText("today.md", "# Today\n");  // on the revision it last read; a new file when it read none
await notes.remove("old.md");
const readings = artidir.database("readings");  // a SQLite database the manifest names
await readings.query("select city, value from reading where value > ?", [21]);  // artidir/databases: { columns, rows, truncated }; it only reads
readings.onChange(() => again());               // artidir/live: a program wrote in it
await labs.open("notes/today.md");              // artidir/folder-open: the desktop app shows it in a tab
await artidir.open("notes/today.md");           // a rel from the app folder
await artidir.open({ ref: "main:apps/lab" });   // another app, by the Ref a list gave
await artidir.openLink("https://example.com");  // ui/open-link: the user confirms
await artidir.request("ping", {});              // a request of the dialect with no method here
artidir.setDirty(true);                         // artidir/dirty
artidir.offer(selection);                       // artidir/offer: the user may send it to an app that takes text
await artidir.send("summaries", { method: "GET", path: "/v1/usage" });  // artidir/send: with the key the user bound to it
artidir.report("info", "Imported 12 rows");     // an entry in the app's log
```

## The session

- **`connect()`** opens the session with the host on its first call and
  resolves to InitialState once the host has sent it; each later call
  returns the same promise. Every other call opens the session when it
  needs it, so calling `connect()` is optional: an app calls it to use
  `state` or `supports()` before anything else, or to hear of changes
  before its first read.
- **`state`** is InitialState, or `null` until the session is open:

  ```jsonc
  {
    "app": "main:apps/tasks",        // the app folder's Ref
    "writable": true,                // false while the manifest is ignored: nothing saves
    "proposes": true,                // present when every save and remove waits for the user
    "files": [                       // the files in data/, with no content
      { "file": "data/board.json", "revision": "sha256:…", "state": "valid", "writable": true }
    ],
    "truncated": false               // true when data/ holds more than it lists
  }
  ```

  It carries revisions, never content: read what you show. A file's
  `writable` is false when it may be read but not saved — its schema is
  unavailable, or the app is read-only. A file that cannot be read has the
  state `unreadable` and no revision; one above `ReadMaxBytes` is
  `too_large`. A standalone `.html` page has `writable: false` and no
  files, and reads only itself.
- **`theme`** is the host's appearance, `"light"` or `"dark"`, once the
  session is open, and `undefined` before. At the handshake and at each
  change, the client sets it as `data-theme` on `<html>` and sets the host's
  style variables on `:root`
  ([`spec/rendering.md` §3](../spec/rendering.md#3-appearance-tokens)).
- **`host`** says which host injected the client: `"desktop"`, the artidir
  desktop app; `"mcp"`, an MCP Apps host that `artidir mcp` serves; or
  `"module"`, a client the ES module made where no host injected one
  ([As a module](#as-a-module)). Branch on it for what only the desktop
  app does, such as `open`.
- **`bridge`** is the bridge version the injected client speaks: `2`.
- **`supports(feature)`** is `true` when the host lists `feature` among its
  extensions: `"artidir/live"`, so `onChange` and `onStale` fire;
  `"artidir/dirty"`, so the host hears `setDirty`; `"artidir/offer"`, so it
  hears `offer`; `"artidir/folders"`, `"artidir/folder-open"`, and
  `"artidir/folder-edit"`, for a folder the user chose;
  `"artidir/databases"`, so a database's `query` is answered;
  `"artidir/waiting"`, so `waiting` is; `"artidir/send"`, so `send` reaches
  the service; and `"artidir/download"`, so a link with `download` saves.
  The desktop app lists them, a device's window may list some, and an
  MCP Apps host lists none. It is `false` until the session is open: ask
  after `connect()`.

## Reading

An app reads any file of its own folder, not only `data/`: `arti.json`,
`README.md`, `assets/…`.

- **`read(file, options?)`** resolves to
  `{ file, content, encoding, revision, state }`.
  - `encoding` is `json` for a `.json` file that is JSON, and `content` is
    its value; `utf8`, and `content` is a string; or `base64`, and
    `content` holds the bytes in base64. A `.json` file that is not JSON
    reads as text, or base64, with the state `invalid_json`.
  - `state` is `valid`, `schema_mismatch` for JSON that fails the schema
    `arti.json` maps to it or the shape it names for it, or `invalid_json`.
  - `revision` is `sha256:` and the hex SHA-256 of the file's bytes. The
    client keeps it as the file's base
    ([Revisions and conflicts](#revisions-and-conflicts)).
  - `{ pointer }`, an RFC 6901 JSON Pointer such as `"/columns/0"`, reads
    one part of a JSON file: `content` is that part and `revision` is still
    the whole file's, which the client does not keep as the base. A pointer
    that is not a JSON Pointer, or into a file whose name does not end in
    `.json`, is `invalid_params`; into a `.json` file that is not JSON, it
    is `invalid_json`.
  - It rejects with `not_found` when the file is absent or the pointer
    names nothing in it, and with `too_large` above `ReadMaxBytes`. In an
    MCP Apps host a read returns at most `MCPReadMaxBytes`: read part of a
    larger JSON file with `pointer`, or keep the data in smaller files.
- **`readMany(query, cursor?)`** reads several files in one round trip.
  `query` is `{ files: [rel, …] }`, read in that order, or `{ glob }`, the
  files that match it in the app folder, sorted by rel
  ([`spec/format.md` §6](../spec/format.md#6-patterns)). It resolves to
  `{ files, truncated, cursor? }`, each item what `read` gives or
  `{ file, error }` with a reason such as `not_found`, so one missing file
  never fails the call.
  - It reads at most `ReadManyMaxFiles` files, and sets `truncated` when
    the query names or matches more, or when a glob's walk of the folder
    stopped at `ScanMaxDepth` folders deep or `ScanMaxEntries` entries.
  - It stops before the content would pass `ReadManyMaxBytes`
    (`MCPReadMaxBytes` in an MCP Apps host), sets `truncated`, and returns
    a `cursor`: the same call with that `cursor` goes on where it stopped.
    A file larger than the whole budget is `too_large`; read it with
    `read`.
  - The client keeps the revision of each file it returns.
- **`list(glob?)`** resolves to `{ entries, truncated }`: the files and
  folders in the app folder that `glob` matches, or all of them without
  one, each as `{ file, kind, size?, modified? }` — `kind` is `file` or
  `folder`, `size` is a file's bytes, `modified` is an RFC 3339 time. It
  returns at most `ListPageMax` entries, walks no deeper than
  `ScanMaxDepth` folders and no further than `ScanMaxEntries` entries, and
  sets `truncated` when it stopped before the end. Hidden names and
  symbolic links are left out.

## Folders the user chose

An app reads its own folder. For anything else on disk — other apps' data,
a folder of logs or pictures — its manifest asks by a name of its own, and
the user chooses the folder
([`spec/format.md` §3.3](../spec/format.md#33-folders)):

```json
{ "arti": 2, "folders": { "labs": { "desc": "The labs to show on one page", "suggest": "main:apps" } } }
```

**`folder(name)`** gives a handle on the folder bound to that request. It
reads, and writes where the request asks to and the user lets it
([Writing in one](#writing-in-one)).

- **`granted()`** resolves to whether the user chose a folder for the name.
  The same is in InitialState: `artidir.state.folders` lists
  `{ name, granted, writable? }` for each request.
- **`read(file, { pointer }?)`** is `artidir.read` for a file below the
  chosen folder: `{ folder, file, content, encoding, revision, state }`.
- **`readMany(files, cursor?)`** reads the files named, in that order,
  within the same budget as `artidir.readMany`. There is no `glob`: a
  chosen folder may hold a whole library, so it is never walked. It gives
  a save no base ([Writing in one](#writing-in-one)).
- **`list(dir?, cursor?)`** resolves to
  `{ folder, entries: [{ file, kind, size?, modified? }], truncated, cursor? }`:
  the entries of one folder — the chosen folder itself without `dir` —
  sorted by name, at most `ListPageMax` a call. Each `file` is a rel below
  the chosen folder, so it can be passed to `read` and to `list` again.
  Pass `cursor` back while `truncated` gives one.
- **`open(file)`** asks the desktop app to open a file below the chosen
  folder in a tab, as a click in its sidebar would: a Markdown note opens
  in Read, and the user's ⌘E edits it there, with the app's own editor
  and none of the app's authority. It resolves to `{ folder, file }`; a
  folder is `unsupported`. Where the host does not list
  `artidir/folder-open`, the client rejects with `unsupported` itself, so
  offer the control only when `artidir.supports("artidir/folder-open")`.
- **`show(file)`** says which file below the chosen folder the app shows
  now, and `show(null)` that it shows none. The desktop app then puts a
  pencil in its toolbar, as for a Markdown file it shows itself, and ⌘E
  does the same: the user's click opens that file in a tab in Edit, with
  the app beside it in a column 280 points wide, so fit the app's list or
  tree in that width. A file it shows next takes the tab's place, in
  Read, and `show(null)` shows the app's own tab again. It
  answers nothing; a folder, a page, or a file the app may not read
  offers no pencil. Call it each time the app shows another file. Where
  the host does not list `artidir/folder-edit` it sends nothing, so offer
  a control of the app's own there, such as `open`, when
  `artidir.supports("artidir/folder-open")`.
- **`onChange(handler)`** and **`onStale(handler)`** are those of
  [Changes on disk](#changes-on-disk), for this folder: `params` carries
  `folder`. They are apart from `artidir.onChange`, which never hears of a
  chosen folder.

A handle shares nothing with the app's own files. A rel means the file
below the chosen folder, and `artidir.save` writes the app's own `data/`.

The app never learns where the folder is: results and errors name the
request and rels below it. Every call rejects with `forbidden` until the
user chooses, and again once they take the folder back, at once. It
rejects with `unsupported` where the host offers no folder, as an MCP Apps
host does not, which `artidir.supports("artidir/folders")` tells apart. So an
app that needs a
folder says so in the page, and shows what it has without it.

### Writing in one

A request that asks to write says so, and the user answers for it apart
from the reading:

```json
{ "arti": 2, "folders": { "notes": { "desc": "Notes to tag", "write": true } } }
```

- **`writable()`** resolves to whether the app may write there. It may be
  false where `granted()` is true: the user let it read alone, or has yet
  to answer. Show the page then without its editing.
- **`save(file, value)`**, **`saveText(file, text)`**, and
  **`remove(file)`** are those of the app's own files
  ([Writing](#writing)), for a file below the chosen folder, with the same
  revisions and conflicts. The client keeps the revision of each file it
  read with `read`, or saved, through the handle; `list` and `readMany`
  give none, so a page that reads the folder again for a list or a search
  never takes another program's change to a note being edited as seen.
  `read` a file before you replace or remove it. A save of a file it never
  read makes it, and is `exists` where it is there.
- While the user edits a file, do not `read` it again: that takes the
  other writer's version as seen, and the next save replaces it. Left
  alone, the save is a `conflict`, and the user chooses.
- A save makes a file, never a folder: in a folder that is not there it is
  `not_found`.
- The files of other apps there are written by those apps' rules: only
  below an app's `data/`, and only what its schemas allow
  (`schema_violation`). `forbidden` is what no app writes there: a page, a
  manifest, instructions for coding agents, an agent's folder, another
  app's outbox, receipts, waiting file, or inbox, and any SQLite database.
- Every save keeps the bytes it replaced in history, under the app's name.

## A database the page reads

An app over many records — trades, readings, events a program keeps — may
ask a SQLite database for what its view shows, in place of files. Its
manifest names the database
([`spec/format.md` §3.11](../spec/format.md#311-databases)):

```json
{ "arti": 2, "databases": {
    "readings": { "file": "readings.db", "desc": "What the sensors wrote" },
    "ledger": { "suggest": "home:lab/ledger.db", "desc": "The lab's own records" }
} }
```

With `file`, it is the app's own, in its `data/`, and the user is asked
nothing. Without, it is another program's, and the user chooses the file in
the desktop app, as they choose a folder. The page only reads either: a
program fills it. An app that names none has none.

**`database(name)`** gives a handle on it.

- **`query(sql, params?)`** runs one statement that reads, and resolves to
  `{ database, columns, rows, truncated }`: the columns' names, and each row
  as an array in their order. Give the page's values in `params`, for the
  `?`s of the statement in order — strings, numbers, and nulls — and never
  join them into its text. An integer past 2^53 − 1 comes as a string, and a
  blob as `{ base64 }`.
- An answer holds at most `QueryRowsMax` rows and `QueryResultMaxBytes`,
  and says `truncated: true` when it stopped there; a statement ends at
  `QueryMaxMs`. So let the statement do the work: `WHERE`, `GROUP BY`, and
  `ORDER BY … LIMIT`, over an index its program made. The next page of rows
  is another statement, from the last row's key on.
- **`granted()`** resolves to whether the page may query it: always for one
  of the app's own, whether or not its file is there yet, and once the user
  chose a file for another program's. The same is in
  `artidir.state.databases`.
- **`onChange(handler)`** and **`onStale(handler)`** hear
  `{ database }` when a program wrote in it, at most once each
  `QueryChangedMinMs`. They say that something changed and not what, so ask
  again; what they hear may turn out to have changed nothing.
- It rejects as any call does ([Errors](#errors)), with `database` beside
  the reason. `not_found`: its file is not there yet, so say that nothing
  filled it. `invalid_params`: a statement that does more than read
  (`detail` `not_a_read`), or one SQLite refuses (`detail` `sql`), whose
  `message` says why. `unavailable`: it cannot be read now, such as `locked`
  or `timed_out`.
- `query` rejects with `unsupported` where
  `artidir.supports("artidir/databases")` is false — a chat, and an app the
  user opened as it was at an earlier moment — so a page that needs the
  database says to open the app in artidir.
- The host adds `database` to the client only in a page whose text holds
  that word, which a call by its name does.

## Writing

An app writes only in its `data/`; a write anywhere else is `forbidden`.

- **`save(file, value)`** writes a JSON value, re-indented, for a `.json`
  file, and resolves to `{ file, revision }`.
- **`saveText(file, text)`** writes a string as UTF-8, for any other file
  in `data/` — Markdown, CSV, text — and resolves to `{ file, revision }`.
- **`remove(file)`** deletes a file in `data/`, passing the revision the
  client holds for it, and resolves to `{ file }`. The bytes stay in
  artidir's history; the next save of the file creates it.

A save creates the file when the client holds no revision for it — never
over a file that exists, and with the folders it needs inside `data/` — and
otherwise replaces it, guarded by that revision. A `.json` file must be JSON
that satisfies the schema `arti.json` maps to it
([`spec/format.md` §8](../spec/format.md#8-data-schemas)); any other file
is stored as given. A file is at most `WriteMaxBytes`, and `data/` holds at
most `DataMaxFiles` files.

In an MCP Apps host where the user lets the agent only propose in the app
([`spec/mcp.md` §2](../spec/mcp.md#2-grants)), `state.proposes` is `true`
from the session's start, and a save or a remove writes nothing: it
resolves to `{ file, proposal }`, the id of the change kept for the user to
accept or reject in artidir, and no revision. The client keeps the file's
base as it was, so the next save is guarded by the file as it is and
replaces that proposal. Check `state.proposes` once, when the session
opens, and say that a change waits where the page would say it was made:
the file reads as it was until the user accepts it. The outbox removes no
settled file in such a session, since each remove would wait as one more.

```js
const waits = (await artidir.connect()).proposes === true;
say(waits ? "This change waits for you to accept it in artidir." : "Removed.");
```

## Revisions and conflicts

A save never overwrites what the app has not seen. The client holds one
revision for each file, its base, and each save and remove of the file
passes it; the file is written only while that is still its revision
([`spec/bridge.md` §4](../spec/bridge.md#4-tools)).

- **Where a base comes from.** InitialState gives one for each file it
  lists; a whole `read`, each file `readMany` returns, and each successful
  save give the file's new one. A pointer read and a notification of a
  change leave it as it was.
- **Absent files.** A whole `read` that rejects with `not_found`, and a
  successful `remove`, mark the file absent: the next save creates it. A
  pointer read that rejects with `not_found` leaves what the client knows,
  since the pointer, not the file, may be what is missing. A file the client holds no base for — InitialState did not
  list it, and nothing read it — is saved as a create as well, which is
  `exists` when the file is there, and cannot be removed. Read such a file
  before you replace or remove it.
- **One file at a time.** Saves and removes of one file run one after
  another, each on the base the one before it left, so quick saves of a
  file never conflict with each other; calls on different files do not
  wait for each other. A call that fails leaves the base as it was.
- **Conflicts.** When another writer — an agent, another view, the user in
  another app — changed the file since the base, a save or remove rejects
  with `{ reason: "conflict", current: { revision, content? } }` and writes
  nothing. `content` is the file as it is now, in the form the save used —
  the JSON value for `save`, a string for `saveText` — when it fits
  `WriteMaxBytes` (`MCPReadMaxBytes` in an MCP Apps host) and can take that
  form; a remove's conflict has none. The client keeps the old base, so
  the same save conflicts again: to keep the app's version, `read` the
  file, which takes its current revision, then save; to keep the other,
  `read` it and show it. When the other writer removed the file, a save or
  remove rejects with `not_found`; a `read` then marks it absent, and a
  save creates it.
- **Saved means resolved.** A save is done only when its promise resolves
  with the new `revision`. A rejection — a conflict, a refused value, an
  I/O error — wrote nothing: keep the user's input on screen and the app
  dirty, and never show it as saved. An app that shows the status of each
  save tracks the latest state it wants for each file, and clears the
  status only when a returned revision is that state's: an older result
  never replaces a newer one on screen.

## Asking the app's agents

An app the user acts in asks its agents through files, and its agents ask
the user through files, all in its `data/`
([`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits)):
an outbox of what the user asks, the receipts of what became of each, and
a waiting file of what the agents wait for. The manifest names them:

```json
{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" }, "waiting": { "file": "waiting.json" } }
```

**`outbox()`** resolves to a handle on them, or to `null` when the
manifest names no outbox, and in a standalone page. It reads the folder's
and the two files' names from the manifest once, and each later call
resolves to the same handle. It saves and removes as `save` and `remove`
do, through the same tools, so it does nothing a page could not do itself
([`spec/bridge.md` §8](../spec/bridge.md#8-the-guest-client)).

- **`ask(kind, body)`** creates one file in the outbox and resolves to
  its id, the file's name without `.json`. The file is
  `{ version: 1, id, at, kind, …body }`: the four members of the envelope
  are the client's, `kind` is the app's own word for what is asked
  (`^[a-z][a-z0-9-]{0,31}$`), and every member of `body`, an object that
  may be left out, is the app's. `answer` is the format's kind, made by
  `answer`: the id `ask` makes never has an answer's form, so the core
  refuses an `ask` of kind `answer` with `schema_violation`. It creates
  the file once and never replaces one, and rejects as a save does.
- **`answer(item, value)`** answers an item of the waiting file: `item` as
  `onWaiting` gives it, and `value` one of `{ allow: true | false }`,
  `{ choice: [the options' ids] }`, or `{ text }`, as the item's `kind`
  takes. The file's id comes from the item: `a-`, then the first 32
  hexadecimal digits of the SHA-256 of its `id`, one zero byte, and its
  `digest`, as UTF-8. That is the name every answer must have
  ([`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits)),
  so an answer from any window lands in one file: the core refuses, with
  `schema_violation`, an answer under any other id and a file of another
  kind under an id of this form. It resolves to that id, or to `false`,
  writing nothing, when that item at that digest is answered
  already, here, in another window, or on a device: the file is there, or
  the receipts hold its id, read from them whatever their state. When what
  the item asks changes, its digest does, and it takes a new answer.
- Both reject with `invalid_params`, writing nothing, when they are given
  what they cannot write: a `body` or a `value` that is not an object, an
  `item` without a text `id` and `digest`, an item of kind `see`, which
  takes no answer, or a `value` without the member the item's `kind`
  takes, or an item marked `unreadable`. An item that does not say its
  kind is answered with what is given.
- Where the manifest says only a window answers its agents,
  `"waiting": { …, "answers": "window" }`
  ([`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits)),
  a view in an MCP Apps host may not make, change, or remove an answer:
  `answer` there rejects with `forbidden` and `detail` `window`, and a
  settled answer is left for a window to remove. Say there to answer in
  artidir.
- **`onReceipts(handler)`** calls `handler(items)` with the receipts'
  items, the newest first, each `{ id, status, at, note?, by? }`: once when
  it is added, and again each time the file changes. `status` is
  `pending`, `done`, `failed`, `refused`, `expired`, or `unknown`; an
  outbox file with no receipt has not been taken.
- **`onWaiting(handler)`** is the same for the waiting file's items, each
  `{ id, digest, since, title, kind, detail?, options?, multi? }`. An
  item whose options cannot be read — one with an empty `text`, or two
  under one `id`, compared exactly — comes in its place without
  `options` and `multi`, with `unreadable: true`, and takes no answer
  ([`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits)):
  show it as asked, and say that its agent must ask it again.
- Each gives `[]` while its file is absent, not named in the manifest, or
  not its shape. A first read that fails for another reason, such as
  `unavailable`, is tried once more half a second later; a later one gives
  nothing until the file's next change. Each file has one read in flight
  at a time and at most one after it, which every change meanwhile
  shares. Everything in the three files is untrusted text: show it as
  text.
- **What is settled is removed.** The client reads the receipts once when
  it makes the handle, and again when a handler is added, on each change,
  and before each answer. After each read it removes each outbox file
  whose receipt is settled — `done`, `failed`, `refused`, `expired`, or
  `unknown` — as the format asks of the page. It judges only receipts of
  the format's shape, and an id's first receipt, the newest, is its
  current one. It removes one file at a time, and a file it could not
  remove is tried again on the next read. A file it found gone, or could
  not remove with `forbidden`, is looked for again once a change names
  that file or a folder that holds it; in a host with no changes it is
  not, for the page's life. A page that would keep what was asked keeps
  it in a file of its own.
- Changes reach the handlers where the host supports `artidir/live` — the
  desktop host — and while the page reports unsaved input too, since the
  user edits neither file. Elsewhere a handler hears its file once, when it
  is added, and the receipts are read again before each answer.

```js
const box = await artidir.outbox();
box.onWaiting((items) => render(items));        // each with its own Allow, choice, or text
async function allow(item, yes) {
  if ((await box.answer(item, { allow: yes })) === false) say("Already answered");
}
```

## What waits in every app

A page can show what every app's agents wait for, on one page: a control
room the user builds as an app. Its manifest asks for the list, and the
user gives it to the app in the desktop app, as they choose a folder
([`spec/format.md` §3.6](../spec/format.md#36-lists-a-page-may-be-given)):

```json
{ "arti": 2, "catalog": { "waiting": { "desc": "Every question on one page" } } }
```

**`waiting(handler?)`** resolves to the list:
`{ apps: [{ app, items, mayAnswer, waiting, outbox?, receipts? }], truncated }`,
each app of `main:apps` whose waiting file the list reads, as the desktop
app's own list gives it
([`spec/api.md` §3](../spec/api.md#3-methods)), without who answered.

- Each item has its `id`, `kind`, `title`, and the rest the waiting file
  gives, and `answer: { id, status? }` once it is answered; one whose
  options cannot be read has `unreadable: true` instead of `options` and
  `multi`, as `onWaiting` gives it. Every text in
  it is another app's, written by its agents: show it as text, never as
  HTML.
- `handler(list)` hears the list again after each change the desktop app
  sees, whether the page reports unsaved input or not, since the list
  holds none of it; `handler(null, error)` when a read fails. It never
  reaches `onChange`, and a change of the app's own data never reaches
  it. Each change is read once, and only the newest read reaches the
  handlers, so an older list or failure never follows a newer one.
- Each `waiting(handler)` adds its handler to those already there: call
  it once. The promise it returns answers its own read, and is not
  ordered with what the handlers hear: a page that shows both drops a
  read whose answer comes after a list its handler heard.
- `truncated` says more waits than the list holds. The Refs it gives name
  files the page cannot read: open the app that asks, with
  `artidir.open({ ref: app })`, for the user to answer there. That opens
  within the page's own source: from an app in the workspace, any app the
  list names; from an app in a mounted folder, none of them (`forbidden`),
  so the page says to open it in the desktop app.
- It gives no answer. The user answers in the desktop app's own list, or
  in the page of the app that asks; `mayAnswer` is true only for the
  page's own app, whose outbox it may write.
- A page that holds the list loads its code only from its own folder's
  code. The core judges where the page's entry lies, which no grant
  minted for an app inside it writes, not what the page loads: a page
  that runs a file in its `data/`, another file of an app inside it,
  or a file of a source whose folder lies in its folder gives the list
  to whoever writes that file. A
  refusal the core judged — `link`, `data`, or `source` — ends the list, and the
  user gives it again once its cause goes; one counted for what the core
  could not judge hides it, and once the core can judge the page again,
  the page as it then is reads it again
  ([`spec/capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes)).

It rejects with `forbidden` (`detail` `not_granted`) until the user gives
the list, and again once they take it back. `artidir.state.catalog` lists
`{ name, granted }` for each list the manifest asks for. It rejects with
`unsupported` where the host gives no list — an MCP Apps host, a device,
a desktop app from before it — which `artidir.supports("artidir/waiting")`
tells apart. So a page that needs the list says so, and that the user
gives it to the app in the desktop app.

## Saving a file for the user

A link with `download` saves what the page made, as on the web, in the
desktop app: the user presses it, or a button whose handler clicks one, and
chooses the place in the system's save panel.

```js
save.onclick = () => {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([csv], { type: "text/csv" }));
  a.download = "report.csv";
  a.click();
};
```

- Its URL is a `blob:` the page made or a `data:` one. A link to an address
  saves nothing: fetch what the app may reach, and save that.
- Only the user's press opens the panel, and each press opens one. Nothing
  tells the page whether they kept the file.
- One file fits in a message, `BridgeMessageMaxBytes` once written in
  base64, so about 9 MB. A larger one, and any file in a window that saves
  none, is reported in the app's log as `Not saved: …`.
- `artidir.supports("artidir/download")` tells such a window apart. In an
  MCP Apps host the link is that host's to follow or refuse; one that
  implements `ui/download-file` takes it through `artidir.request`.

## Errors

Every call that reaches the core — the reads and writes, `list`, and
`open` — rejects with an object whose `reason` is one of
[`spec/api.md` §5](../spec/api.md#5-errors)'s values, with that error's data
beside it; never with a string or an `Error`. The ones an app meets:

| `reason` | When | Beside it |
|---|---|---|
| `not_found` | The file is absent, or a pointer names nothing in it | `ref` |
| `conflict` | The base is no longer the file's revision ([Revisions and conflicts](#revisions-and-conflicts)) | `current` |
| `exists` | A save creates a file that is there | `ref` |
| `forbidden` | A write outside `data/`, to a file the app keeps read-only (`detail` `read_only`), or, in an app inside an app, to the page of an app around it, or where a folder above cannot be judged (`detail` `entry_unknown`) | `ref`, `op`, `detail` |
| `invalid_json`, `schema_violation` | A `.json` file's new content is not JSON, or fails its schema or the shape `arti.json` names for it | `offset`; `pointer` and `keyword` |
| `too_large` | A cap of `spec/limits.md`: a file too large to read or write, a full `data/` | `cap`, `limit`, `actual` |
| `unavailable` | The storage cannot be reached now: a full disk, a stopped request, or a file still in the cloud (`detail` `not_downloaded`): on the Mac `read` brings it, waiting a few seconds, and `readMany` never does | `detail` |
| `unsupported` | `open` outside the desktop app | — |
| `invalid_ref`, `invalid_params` | A rel that breaks its rules, or arguments the call refuses | `pointer`, for `invalid_params` |

Calls made at once wait their turn: the desktop host takes
`BridgeInFlightMax` at a time, and the client sends each of the rest as one
is answered, so none fails for being one too many. Many files still come
sooner with one `readMany`.

When the host answers a call with a JSON-RPC error instead of a result, the
call rejects with that error's `data`, or `{ reason: "internal", message }`
when the error has none. `connect()` and `openLink` reject with the host's
JSON-RPC error, `{ code, message }`, as it is.

## Changes on disk

- **`onChange(handler)`** calls `handler(file, params)` when a file or a
  folder under the app's `data/` changed on disk — an agent wrote it,
  another view saved it — while the app has reported no unsaved input.
  `file` is the rel of the file, or of a folder such as `data/notes` when
  the change is to the folder as a whole; `params` is
  `{ file, revision }`, `revision` `null` when the file is gone, or
  `{ dir }`. Re-read the file, or re-list the folder: the client does not
  take the revision a notification carries, so a save of the file before
  that read meets a conflict. The app never hears of its own saves.
  An app that shows a folder of files keeps each as it last read it, by
  its rel, and reads again the one named alone: reading the whole folder
  for each file an agent writes costs more with every file. It reads the
  folder when `file` is the folder, or one that holds it.
- **`onStale(handler)`** is the same, while the app has reported unsaved
  input with `setDirty(true)`: keep the input, say that the file changed on
  disk, and let the user choose. Once the app reports clean, `onChange`
  follows for each file and folder it was told of.

Both fire only where the host supports `artidir/live` — the desktop host —
and only once the session is open, so an app that follows changes opens it
at start ([`spec/bridge.md` §5](../spec/bridge.md#5-artidir-extensions)).
Elsewhere, re-read when the user asks.

## Unsaved input and teardown

- **`setDirty(value)`** reports whether the app holds input it has not
  saved. It sends only a change, and only to a host that supports
  `artidir/dirty`; elsewhere it sends nothing. While an app is dirty, the
  desktop host asks the user before its tab, its window, or the app closes,
  and before the app reloads — Save All, Discard, or Cancel — and never ends
  it to free memory. Set it `true` when input starts and `false` once the
  save that holds it has resolved.
- **`onTeardown(handler)`** calls `handler()` when the host is about to end
  the view, as when its tab closes or the user chose Save All: flush what
  the user typed. A handler may return a promise. The client answers the
  host once every handler has settled, at once when there is none, and one
  that throws or rejects does not hold the others; the desktop host waits
  at most 500 ms ([`spec/bridge.md` §7](../spec/bridge.md#7-lifecycle)).
  After Discard it is not called: the view ends with what the user gave up.

## Offering text to another app

**`offer(text)`** tells the host what the page offers the user to send
to an app that takes text: the selection, the line under the pointer, a
link. `offer()`, or `offer(null)`, says it offers nothing now. In a host
that supports `artidir/offer`, the desktop app shows Send in the app's
toolbar while an offer holds; the user's click lists the apps whose
manifest names an inbox
([`spec/format.md` §3.8](../spec/format.md#38-what-an-app-takes)), shows
the whole text, and sends it there as one file. Elsewhere it sends
nothing.

- It answers nothing. The page learns neither which apps take text nor
  whether the user sent it, and it cannot send: only the user's click
  does.
- The host keeps the newest offer, which replaces the one before and
  opens nothing by itself, and it ends with the page. A text
  `inbox.send` would refuse is no offer: above `InboxSendMaxBytes`
  (64 KiB), empty, or not text it takes, such as one with a control
  character, an override, or tags that hide words
  ([`spec/api.md` §3](../spec/api.md#3-methods)).
- The user sees the whole text before sending it, with every invisible
  or direction-changing code point made visible but the selectors,
  joiners, and flag tags that mean something where they stand
  ([`spec/cli.md` §2](../spec/cli.md#2-reports)), and what is sent is
  what they saw.
- Offer as the user's choice changes, and `offer()` once nothing is
  chosen, so Send never stands for text the page no longer shows.

## Sending with a key the user named

An app may ask, by a name of its own, to use a key the user keeps with
`artidir-keys`, at one of the hosts in its `network`
([`spec/format.md` §3.9](../spec/format.md#39-keys)):

```json
{ "arti": 2, "network": ["api.example.com"], "keys": { "summaries": { "host": "api.example.com", "desc": "To summarize a note" } } }
```

**`send(key, { method, path, headers?, body? })`** sends one request to
that host with the key the user bound to the request `key`, in the
desktop app, and resolves to the service's answer: `{ status, type, body }`
for text, or `{ status, type, base64 }`. A status that is not 2xx is an
answer too: check `status`.

```js
const answer = await artidir.send("summaries", {
  method: "POST", path: "/v1/summarize",
  headers: { "Content-Type": "application/json" }, body: JSON.stringify({ text }),
});
if (answer.status === 200) show(JSON.parse(answer.body));
```

- `method` is `GET`, `POST`, `PUT`, `PATCH`, or `DELETE`; `path` begins
  with `/`; `body` is a string, sent as its UTF-8 bytes. Only these and
  `headers` go; `key` is the name in the manifest, a string, or it
  rejects with `invalid_params`.
- The page is not given the key, nor the user's name for it: an answer
  that holds the key's own text is withheld, though not one a service
  gives back in another form, encoded or in part.
  `InitialState.keys` says, for each request, whether the user bound a
  key (`granted`): offer the action only then.
- Until the user binds a key and consents to the app's hosts, it rejects
  with `forbidden` (`detail` `not_granted`); another error of the
  core's check comes with its own reason. When `artidir-keys` refuses
  or cannot send, it rejects with `forbidden`, `invalid_params`, or
  `unavailable`, and `detail`, the program's code, says whether the
  request may have reached the service: send it again only when it did
  not. Requests run one at a time.
- In a chat or on a device it rejects with `unsupported`.

## Opening

- **`open(file)`** asks the desktop app to open a file of the app folder in
  a tab, under that file's own contract, so opening grants nothing. It
  resolves to `{ ref }`, the Ref it opened. **`open({ ref })`** opens
  another artifact in the app's source the same way, such as an app the
  list of what waits names. In an MCP Apps host it rejects
  with `unsupported`: offer it only when `host` is `"desktop"`.
- **`openLink(url)`** asks the host to open a web page, in place of a link
  or `window.open`, which the sandbox refuses. The desktop host shows the
  whole URL and opens the default browser only when the user confirms, and
  it offers only `http` and `https`. It resolves once the page is open, and
  rejects with the host's JSON-RPC error, which has no `reason`: in the
  desktop host code `-32000`, with the message `Invalid URL` for any other
  URL, or `Link opening denied by user`
  ([`spec/bridge.md` §6](../spec/bridge.md#6-other-mcp-apps-requests-in-the-desktop-host)).
- **`request(method, params)`** sends the host a request of the MCP Apps
  dialect that has no method here, such as `ui/request-display-mode`. It
  resolves to the host's result and rejects with its JSON-RPC error, both
  as they are.

## The reporter

The client reports, by itself, what an app's author cannot see in the
sandbox: uncaught errors, promise rejections that nothing handled, requests
the content security policy blocked, and each `console.error`. Each becomes
an entry in the app's log on this machine, which `artidir logs <app folder>`
prints, and `arti_diagnostics` in a chat. The desktop host takes entries
before the session opens, so an app that fails while loading is still
heard. In an MCP Apps host they go through the `arti_log` tool once a
session is open; the reporter opens one itself only when none opened within
`ReporterConnectMs` of load while entries wait.

- **`report(level, message, source?, line?)`** adds an entry of the app's
  own. `level` is `"error"`, `"warning"`, or `"info"`; an entry with any
  other is dropped. `message` is text, cut at `DiagnosticMessageMaxBytes`;
  `source` and `line` say where it happened. It returns nothing and never
  throws.
- An app that catches an error it cannot handle shows it, and reports it
  or passes it to `console.error`.
- At most `DiagnosticsRateMax` entries a minute leave a view; the rest are
  dropped. An entry is untrusted text, kept for diagnostics: it is never
  authority.

## As a module

An app made in a workspace is one file with no build step, and uses
`window.artidir`. For an app built with a bundler from a copy of `kit/`,
`dist/artidir-client.mjs` is the same client as an ES module; no registry
holds `@artidir/client`. Its default export is `window.artidir`: the client
the host injected, which is in place before any module runs, so a view never
opens two sessions — or, where no host injected one, a client the module
makes, whose `host` is `"module"`. Each method of `window.artidir` is also
a named export of the same name, which calls the default export's.
`state`, `theme`, `host`, and `bridge` are read from the default export.

```js
import artidir, { read, save } from "@artidir/client";

const board = (await read("data/board.json")).content;
// … the user changes the board …
await save("data/board.json", board);
if (artidir.host === "desktop") showOpenButton();
```

The bundle must still build into one self-contained entry
([`spec/rendering.md` §4](../spec/rendering.md#4-authoring-and-bundling)).
An app may use the MCP Apps SDK's `App` class instead, since the dialect is
the same; it then names its `app` in each call itself and leaves
`window.artidir` unused
([`spec/bridge.md` §8](../spec/bridge.md#8-the-guest-client)).

## The house style

An app owns its look. `artidir scaffold <template> <folder> --style kit`
gives a new app the kit's house style instead of the template's own: it
replaces the template's `<style id="look">` block with the kit's tokens, its
house style, and the template's properties drawn from those tokens
([`templates/README.md`](../templates/README.md)). The tokens are the MCP
Apps style variables, as fallbacks that any value the host sends outranks;
they follow the reader's light or dark appearance and the host's
`data-theme`. The house style styles plain elements — headings, buttons,
inputs — on those tokens, and adds a few classes; its rules are in the block
the scaffold writes. Both sit in cascade layers, so any rule of the app's
own outside a layer wins. An app with a look of its own uses neither, and
still follows light and dark through the tokens the host injects
([`spec/rendering.md` §3](../spec/rendering.md#3-appearance-tokens)).
