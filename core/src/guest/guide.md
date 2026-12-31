# Writing an artidir app

An app is a folder that contains `app.html`. It needs no manifest, no build
step, and no copy of a client library: the host injects `window.artidir`.

Start from a template — `artidir scaffold <template> <folder>`, or
`arti_create_app` with `template` in a chat — rather than from nothing: each
is a working app with its data in `data/`, a schema for each JSON file, and
a `README.md` that says what each data file holds. They are listed under
Templates below. The first section of an app's `README.md` is its brief,
which artidir shows with the app: replace the template's placeholder there
with a sentence or two of what this app is for.

What every app needs comes first, up to Checking and debugging. Each section
after it is for an app that does what its title says: read those the request
needs.

## Three rules

1. **It reads its own folder**: every file in the app folder and below,
   except hidden ones. It also reads each folder the user chose for a name
   `arti.json` lists in `folders` (see Folders), and queries each
   database it lists in `databases` (see A database the page reads).
2. **It writes only inside `data/`**: it creates and replaces files there,
   each save guarded by the revision it read, and may delete them. A file
   ending in `.json` must be valid JSON and satisfy the schema that
   `arti.json` maps to it. Nothing else of its own is ever written — not
   `app.html`, not `arti.json`, not the schemas. It writes in a folder the
   user chose only where they let it do that as well (see Folders).
3. **Nothing else**: no other folder, no other source, and no network
   unless the user consents to the host names `arti.json` lists in
   `network`.

## The client

```js
const board = await artidir.read("data/board.json");   // { content, revision, state }
await artidir.save("data/board.json", next);           // JSON; the base revision is tracked
await artidir.saveText("data/notes/today.md", "# Today\n");
await artidir.remove("data/notes/old.md");
const { files } = await artidir.readMany({ glob: "data/notes/*.md" });  // many files, one call
const { entries } = await artidir.list("data/notes/**");            // [{ file, kind, size?, modified? }]
artidir.onChange((file) => reload(file));              // changed on disk, never by the page's own save
artidir.onStale((file) => offerTheirs(file));          // the same, while the page holds unsaved input
artidir.setDirty(true);                                // unsaved input: close waits; false once saved
artidir.onTeardown(() => saveNow());                   // the host is about to end the app
await artidir.open("data/notes/today.md");             // a file of the app, in a tab of the desktop app
await artidir.openLink("https://example.com");         // a web page, once the user confirms
const { writable, proposes } = await artidir.connect();  // optional: the session, before the first read
```

- **What a read gives.** `content` is a `.json` file's value, and a string
  for text. `state` is `valid`, `schema_mismatch`, or `invalid_json`, whose
  content is text. `readMany` gives each file as `read` does, or as
  `{ file, error }` with a reason such as `"not_found"`; no match is an
  empty list. When it gives a `cursor` there is more: call
  `readMany(query, cursor)`.
- **A call that fails rejects with an object whose `reason` says why.**
  `not_found`: the file is not there yet, so start empty, and the first save
  creates it. `schema_violation`: the value fails the schema, and `pointer`
  names the member. `forbidden`: a write outside `data/`, or while the
  manifest is not valid. `exists`: a save would create a file that is
  there already, so read it first. Calls made at once wait their turn;
  many files come sooner with one `readMany`.
- **A save never overwrites silently.** It makes the folders it needs, and
  is held to the revision last read or saved, so read a file the user is
  editing again only to settle a conflict. One that meets a newer revision
  fails with `conflict` and `current`, `{ revision, content }`. Where the
  user added an entry to a list or a day, `read` the file again, add it to
  what is there, and save: nothing is lost, and nothing need be asked. Where
  both changed the same text, keep what the user typed and let them choose:
  `read` the file, then save what they typed, or show what is there.
- **Saved means the promise resolved.** Keep the input on screen, and the app
  dirty, until then: while it is dirty, the desktop app asks before it
  closes. An `onTeardown` handler may return a promise, and has half a
  second. It saves text the user was writing; a form half filled is no
  entry, so keep it as a draft in a file of its own, or let it go.
- Where `proposes` is `true`, a save or a remove resolves to
  `{ file, proposal }` and the file reads as it did until the user accepts
  the change in artidir: say that it waits, not that it was saved.

## The manifest

`arti.json` is optional, and every member but `arti` is:

```json
{
  "arti": 2,
  "name": "Reading",
  "desc": "Books to read, being read, and read",
  "icon": "book",
  "accent": "#3f4fd8",
  "schemas": {
    "board.json": "schemas/board.v1.json",
    "days/*.json": "schemas/day.v1.json"
  }
}
```

- `icon` is one of the names under Icons; `accent` is `#rrggbb`. The
  app's icon is a picture you design for it, in `drawing`
  ([The app's icon](#the-apps-icon)).
- `schemas` maps a file in `data/`, or a pattern (`*` within a name, `**`
  across folders), to a JSON Schema (draft 2020-12) in the app folder,
  outside `data/`. A save that fails its schema is refused; a `.json` file
  with no schema need only be JSON.
- `network` lists the hosts the page may `fetch` and show images from, as
  `["api.example.com"]`, once the user agrees. Leave it out unless the
  request needs one, and read [Data from the network](#data-from-the-network)
  before you count on one.
- An `arti.json` that is not valid leaves the whole app read-only: run
  `artidir check` after each change to it.

## What fails in the sandbox

The app runs in a sandboxed frame with an opaque origin and a strict content
security policy. These fail, most of them silently:

- `indexedDB` and `document.cookie` throw: keep state in `data/` with
  `artidir.save`, or in `localStorage`, which works and keeps each key as
  a file in the app's `data/storage/`. `sessionStorage` lasts while the
  page is open.
- `alert`, `confirm`, and `prompt` are blocked, and `confirm` answers
  `false` at once: ask in the page.
- A `<form>` sends nothing anywhere. Its `submit` event does fire, for
  Return and for its button, so handle it there, with `preventDefault()`;
  a `method="dialog"` form closes its dialog.
- Links, `window.open`, and `location` go nowhere: use `artidir.openLink`
  for a web page and in-page state for the rest. An `<a download>` does
  save, where the user chooses, what the page made: a `blob:` or `data:`
  URL, on the user's press, in the desktop app.
- Scripts, styles, fonts, and media load only from the file itself (inline,
  `data:`, or `blob:`): build a single file, with a library's text inside
  it. `check` names each script and stylesheet a page loads from
  elsewhere (`external_code`).
- Network requests and images from the web fail unless `network` lists the
  host and the user consented.
- `eval`, `new Function`, and a worker at a URL fail. WebAssembly runs, and
  so does a worker made from text in the page, for work that would freeze
  it: `new Worker(URL.createObjectURL(new Blob([code])))`. A worker has no
  `artidir`: the page reads and saves, and passes it the data with
  `postMessage`. A chat may run neither, so say so in the page there.

## Checking and debugging

- `artidir check <app folder>` reports manifest issues and code that will
  fail in the sandbox; `--strict` exits 1 on an error, and 0 on a warning,
  such as data that fails its schema: read what it prints.
- `artidir logs <app folder> --since PT2M` prints what the app reported:
  uncaught errors, rejected promises, blocked requests, and what it passed
  to `console.error` — so where the app catches an error it cannot handle,
  it shows it and passes it to `console.error`.
- `artidir open <app folder>` opens it in the desktop app.

## Folders

An app that shows files it does not own — other apps' data, a folder of
logs or pictures — asks for the folder by a name of its own in `arti.json`,
and the user chooses the folder when the app opens in the desktop app:

```json
{ "arti": 2, "folders": { "labs": { "desc": "The labs to show on one page", "suggest": "main:apps" } } }
```

```js
const labs = artidir.folder("labs");
if (await labs.granted()) {
  const { entries } = await labs.list();                 // one folder a call: [{ file, kind }]
  const apps = entries.filter((e) => e.kind === "folder").map((e) => `${e.file}/data/status.json`);
  const { files } = await labs.readMany(apps);           // each { file, content, revision } or { file, error }
  labs.onChange((file) => reload(file));                 // a file in it changed on disk
}
```

- A name is a lowercase letter, then lowercase letters, digits, or hyphens.
  `desc` says what the folder is for; `suggest` is a Ref the question
  offers first, and grants nothing.
- Files are named below the chosen folder, wherever it is: the app never
  learns its place. What the app itself keeps, it saves in its own
  `data/`.
- To change what is there — edit a note, make one — add `"write": true` to
  the request, and only then: the user answers for it apart, and may let
  the app read alone. Where `await labs.writable()` is true,
  `labs.saveText(file, text)`, `labs.save(file, value)`, and
  `labs.remove(file)` work as they do in `data/`: read a file before
  replacing it, and a save of one never read makes it (`exists` where it is
  there). A save makes no folder. Another app's files are written only
  below its `data/`, by its schemas, and never what it asks its agents.
- There is no glob: `list(dir)` gives one folder's entries, and
  `readMany([...])` reads the files it is given, a missing one as
  `{ file, error: "not_found" }`.
- Once the user chooses, the page runs again from its start, with the
  folder: it need not poll `granted()`.
- Until the user chooses, and in a chat, every call rejects (`forbidden`,
  or `unsupported` where no folder can be chosen): say so in the page and
  show what the app has without it.

## A database the page reads

A page over many records a program keeps — trades, readings, events — may
ask a SQLite database for what its view shows. An app whose data is a file
or a few needs none of this. Name the database in `arti.json`:

```json
{ "arti": 2, "databases": { "readings": { "file": "readings.db", "desc": "What the sensors wrote" } } }
```

```js
const readings = artidir.database("readings");
const { columns, rows, truncated } = await readings.query(
  "select city, max(value) from reading where day >= ? group by city order by 2 desc limit 50",
  ["2026-01-01"]);                                     // each row is an array, in the columns' order
readings.onChange(() => show());                       // a program wrote in it: ask again
```

- `file` is a path in the app's own `data/`: the page queries it with no
  question to the user. Leave `file` out for another program's database:
  the user chooses the file in the desktop app, `suggest` is a Ref the
  question offers first, and until then a query rejects with `forbidden`.
- **The page only reads.** A program fills the database, and makes its
  tables and an index for each view; a page cannot save in one, so what the
  user types goes in a file in `data/`. Say in `README.md` which tables and
  columns the page needs.
- One statement a call, with its values in the list, never joined into its
  text. An answer holds at most 10,000 rows and says `truncated` when there
  are more, and a statement has two seconds: group, order, and limit in SQL.
- `not_found` means no program has made the file yet: say so in the page. A
  chat answers `unsupported`: the page says to open the app in artidir.
- artidir keeps no history of a database and checks no schema of it. What
  the user would want to undo, or read in a chat, belongs in files.

## Data from the network

With a host in `network` and the user's consent, in the desktop app:

- `<img src="https://api.example.com/a.png">` shows.
- `fetch` and WebSocket connections reach the host, but **`fetch` reads an
  answer only from a host that lets any page read it** (CORS). The page's
  origin is `null`, so the answer must carry
  `Access-Control-Allow-Origin: *`. Many sites, feeds, and APIs send none:
  the request arrives, and the page gets `TypeError: Load failed`, which
  names no cause. Nothing in the page or in artidir changes that.

So ask the host before you build on it, and look for that header:

```sh
curl -s -o /dev/null -D - -H 'Origin: null' https://api.example.com/items
```

Where it is missing, keep the host out of the page: a script or an agent
fetches the data and writes it into the app's `data/` with `artidir put`,
and the page reads the file and hears it change. That also works in a chat,
where an app has no network. A host that takes a key goes through
[a key the user named](#a-key-the-user-named), which needs no
such header.

## A line on the tile

An app says what it holds now where the user sees it without opening it:
`arti.json` names a JSON file in `data/`, and the desktop app shows its
line and its count on the app's tile.

```json
{ "arti": 2, "tile": { "file": "status.json" } }
```

```json
{ "line": "3 builds wait for you", "count": 3 }
```

- Whoever changes the data writes the file with it: the page after a save,
  or the agent that fills the app, in the same run.
- `line` is one short line of text; `count` is a whole number, or an array
  whose length counts. They are read at `/line` and `/count`; name others
  with JSON Pointers: `"tile": { "file": "board.json", "count": "/cards" }`.
- A tile fails nothing: a file that is missing or of another shape shows no
  line. `artidir check` says `tile_empty` when it shows nothing.

## The app's icon

Every app has a picture of its own, which you design: one object or scene
that says what this app is for, so that someone would name the app from it.
Write it in `arti.json` as `drawing`; make no image file. The desktop app
draws it on glass, in the accent.

```json
{
  "arti": 2, "name": "Today", "icon": "sun", "accent": "#189fd0",
  "tile": { "file": "today.json" },
  "drawing": [
    { "d": "M36 86A28 28 0 0 1 92 86Z" },
    { "d": "M8 95H120", "line": 7, "light": "dim" },
    { "d": "M35 57L24 46", "line": 10, "value": 0 },
    { "d": "M64 45V29", "line": 10, "value": 1 },
    { "d": "M93 57L104 46", "line": 10, "value": 2 }
  ]
}
```

- **First the idea.** Say in a sentence what the app is for and what makes
  it unlike the apps beside it, then find what shows that: a sieve for an
  app that finds the few among many, a lamp over a page for a desk agents
  work at. A chart, a book, a gear, or a magnifying glass that would suit
  any app of its kind is not its picture, nor is one another app has.
- **The square is 128 wide**, and the first part is at the back. `d` is an
  SVG path; with `line`, a round line that wide along it; without, filled.
  Three to nine parts, 12 clear of the edges, no line under 5: it is seen
  at 24 points too.
- **`light`** is `lit`, the default; `dim`, behind; `amber`, the one point
  the picture turns on, at most one; `cut`, a place not filled yet; or
  `clear`, which takes its path out of the parts under it: the lines on a
  page, a gap between two things that overlap.
- **`value`**, when a part stands for something the app holds: the place in
  the array `values` of the tile's file, from 0. A number above 0, up to 1,
  lights the part, 0 or `null` leaves it cut into the glass, and
  `{ "value": 1, "new": true }` makes it amber: new, or waiting for the
  user. Whoever changes the data writes `values` in the same save; until
  then the part is as `light` says.
- `artidir check` says `drawing_invalid` where a drawing cannot be drawn,
  and `drawing_value` for a part whose value the file does not give.
- When an agent that fills the app is late or failed, the icon goes gray by
  itself: never write that into the values.
- Keep `icon`, the nearest name under Icons: it shows where a drawing
  cannot.

An app that is itself a chart may name a shape in `tile` instead, drawn
from the same `values`: `"tile": { "file": "status.json", "shape": "rings" }`.

| Shape | Good for | A value is | At most |
|---|---|---|---|
| `bars` | days or trades, up and down | from -1 to 1, up or down from the middle | 7 |
| `cells` | a few things, each there or not | how brightly it is lit | 7 |
| `curve` | a distribution, a rise and a fall | its height | 24 |
| `grid` | many items, done or not | how brightly it is lit | 16 |
| `line` | where a measure is heading | its height | 24 |
| `meters` | two to four parts, side by side | how much is filled | 4 |
| `rings` | goals, each part done | how much is closed | 4 |
| `steps` | what accumulates: a balance, a count | its height | 12 |

A value is a part of the whole, so divide before you write it. Of a longer
list the last are drawn, and an empty list draws the shape with nothing in
it yet. `artidir check` says `tile_shape` when the shape is not drawn, or
not as its values say.

## Asking an agent, and answering one

An app the user acts in — a desk of jobs, a chat with an agent, approvals —
asks through files and is answered through files. artidir runs nothing: a
program the user runs carries the files out. `arti.json` names them, all in
`data/`:

```json
{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" }, "waiting": { "file": "waiting.json" } }
```

- **The page asks and answers through `artidir.outbox()`**, which is
  `null` when `arti.json` names no outbox. It makes each file, names it,
  and removes it once its receipt is settled; the page makes none by
  hand:

  ```js
  const box = await artidir.outbox();
  const id = await box.ask("message", { text });   // one file, created once
  box.onReceipts((items) => showReceipts(items));  // now, and on each change
  box.onWaiting((items) => showWaiting(items));    // what the agents wait for
  if ((await box.answer(item, { allow: true })) === false) say("Already answered");
  ```

  `ask(kind, body)` creates `{ version: 1, id, at, kind, ...body }` in the
  outbox and resolves to its `id`; `kind` is the app's own word, and every
  member of `body` is the app's. `answer(item, value)` takes an item as
  `onWaiting` gives it, and `{ allow: true | false }`, `{ choice: [<option
  ids>] }`, or `{ text }`, as the item's `kind` takes; it resolves to
  `false`, writing nothing, when that item at that digest is answered
  already, here or in another window.
- **The page shows each receipt**, `{ id, status, at, note?, by? }`, the
  newest first. `status` is `pending`, `done`, `failed`, `refused`,
  `expired`, or `unknown` — begun, and whether it finished cannot be told,
  so it is never tried again. A thing asked with no receipt has not been
  taken: say so, and say when no agent has written for a while.
- **The agent takes and settles** each outbox file with the command line,
  which keeps the receipts as the format rules them: `artidir take <app>`
  writes `pending` for the oldest file with no receipt and prints it, or
  exits 1 with `not_found` when none waits; `artidir settle <app> <id>
  <status> [--note <text>]` sets what became of it. So an `id` is taken
  once, a `pending` receipt stays until it is settled, and the receipts
  stay within 200. A longer result is a file in `data/` that the note
  names, such as `data/answers/<id>.md`; say in the app's `README.md`
  where it goes.
- **The agent asks the user** in the waiting file, which only it writes:
  `{ "version": 1, "items": [{ "id", "digest", "since", "title", "kind",
  "detail"?, "options"?: [{ "id", "text" }], "multi"? }] }`. No two items
  share an `id`. `kind` is `allow` (yes or no), `choose` (of `options`),
  `text`, or `see` (shown only). `digest` changes whenever what is asked
  changes.
- **An answer** is an outbox file of kind `answer`: `{ ..., "kind":
  "answer", "item": <the item's id>, "digest": <as shown>, and one of
  "allow": true | false, "choice": [<option ids>], "text": "…" }`. Its
  `id` is the one the item and the digest give, which `answer` computes:
  `a-` and the first 32 hex digits of the SHA-256 of the item's id, a zero
  byte, and the digest, as UTF-8 — `run-42` at `sha256:9f2c` is
  `a-72449e00c33658fb97246f6bf6663dd5`. An answer under another id, and a
  file of that form of another kind, are refused. The agent gives an
  answer only while the item still has that digest, and settles it
  `expired` otherwise, as `take` does. Before it settles an answer, it
  takes the item out of the waiting file or gives it a new digest: an
  item left as it was is asked again once its receipt makes room.
- Where `"waiting": { …, "answers": "window" }`, only a window answers:
  an agent's or a chat's write of an answer is refused with `forbidden`
  (`detail: "window"`), `answer` in a chat's view too, so the view says to
  answer in artidir.
- The client removes each outbox file once its receipt is settled: a page
  that shows what was asked beside its answer keeps a copy in a file of
  its own.
- A write of another shape to these files is refused with
  `schema_violation` and the pointer of what is wrong, so `schemas` need
  not name them. Times are RFC 3339
  with an offset.
- An agent that carries out an outbox decides what it will do with each
  file and bounds it: anyone who may write the app's `data/` may ask. Its
  card's `fills` name the receipts file and the waiting file.

## Every app's questions on one page

A page may show what every app's agents wait for: its manifest asks for
the list, and the user gives it to the app in the desktop app.

```json
{ "arti": 2, "catalog": { "waiting": { "desc": "Every question on one page" } } }
```

```js
const show = (list) => render(list.apps);   // [{ app, items: [{ id, kind, title, answer? }] }]
artidir.waiting((list) => list && show(list)).then(show, (e) => say(e.reason));
// a row's button: artidir.open({ ref: app.app }), where the user answers
```

- It reads; it answers nothing. The user answers in the desktop app's own
  list, or in the page of the app that asks.
- Every text in it is another app's: show it as text, never as HTML, and
  keep none of it in `data/`.
- The page loads its code only from its own folder's code, never from its
  `data/` or from an app inside it: whoever writes a file the page runs
  reads the list.
- Until the user gives the list it rejects with `forbidden`; in a chat,
  on a device, or in an older desktop app, with `unsupported`: say what to
  give, and where.

## Text another app sends

An app may say that it takes text from the user's other apps, and where:
`arti.json` names one folder directly in `data/`.

```json
{ "arti": 2, "inbox": { "folder": "inbox", "ext": "txt", "desc": "Something to do" } }
```

- Each file there is one thing taken, as text, word for word, with no
  sender. The page, or the agent that fills the app, reads each, makes of
  it what the app keeps, and removes it with the revision it read: a page
  with `artidir.remove`, an agent with `arti_delete` or
  `artidir delete --base`.
- artidir's windows send there when the user chooses to, and name each
  file by the time, as `20261221-093000.txt`; an agent creates one under
  its own grants. Show every word as text: whoever may write the folder
  may have written it.
- A page offers what the user may send to another app with
  `artidir.offer(text)`, and `artidir.offer()` once it offers nothing; it
  learns nothing back.
- `inbox` grants nothing and narrows nothing, and is never the outbox
  folder.

## A key the user named

An app may ask to use a key the user keeps with `artidir-keys`, by a name
of its own, at one of its `network` hosts; the user binds one in the
desktop app, and the page sends with it without ever holding it.

```json
{ "arti": 2, "network": ["api.example.com"], "keys": { "summaries": { "host": "api.example.com" } } }
```

```js
const answer = await artidir.send("summaries", { method: "GET", path: "/v1/usage" });
// { status, type, body }; a status that is not 2xx is an answer too
```

- Until the user binds a key it rejects with `forbidden`; in a chat or on a
  device, with `unsupported`: say what to bind, and where.
- A refusal's `detail` says whether the request may have reached the
  service: send it again only when it did not.

## An agent that fills an app

When a script, a scheduled routine, or you write an app's data from outside
the app — a daily brief, an import, a digest — describe that agent in a
card, so the user sees it in artidir's Agents section and how it stands. A
card is a folder's `arti.json` with an `agent` member, by default in
`agents/<name>/` at the workspace's root:

```json
{
  "arti": 2,
  "name": "Morning brief",
  "icon": "news",
  "agent": {
    "fills": ["main:apps/brief/data/brief.json"],
    "expect": "P1D",
    "where": "cloud",
    "runner": "Claude Code routine",
    "uses": ["GitHub", "Gmail"]
  }
}
```

- `fills`, required: the Refs of the files or folders it writes. `expect`:
  the longest it lets pass between writes — weeks (`P1W`), or days, hours,
  and minutes (`P1D`, `PT6H`, `PT30M`); leave it out for an agent that
  works on request. Every fill is held to it, so the agent is late when any
  one stops; a fill that changes more slowly says so itself:
  `{ "ref": "main:apps/brief/data/weekly", "expect": "P1W" }`. `where`:
  `this-mac`, `cloud`, or `provider`. `runner`: what runs it. `uses`: the
  services it uses.
- A card claims no schedule that does not run: until the agent's schedule
  is installed, its `runner` says it runs by hand, as `by hand: sh
  run/run.sh`, and the card holds no `expect`, or the agent shows late for
  a schedule nothing keeps.
- The card grants nothing and runs nothing: artidir reads it, and the files
  it names, to show whether the agent is on time, late, or wrote data its
  app cannot use.
- After each run's writes succeed, a runner may record the run in `runs/`
  beside the card, one new file per run named by its start in UTC:
  `runs/20261006T201504Z-import.json` holding `{ "version": 1, "start",
  "end", "outcome": "ok" | "failed" | "interrupted", "job"?, "note"?,
  "steps"?: [{ "step", "ok", "note"? }], "wrote"?: [{ "ref", "revision" }]
  }`, times in RFC 3339 with an offset. artidir shows the newest runs,
  and a last run that failed asks the user for attention. Never replace a
  record; prune old ones.
- Keep it true: when the task changes what it writes, how often, or where
  it runs, change the card with it. Never put a key, a token, or a password
  in the folder.
- Write the app's data as any writer does: each save names the revision it
  read (`artidir put <file> --base <revision> --by <name>`), so a save made
  twice changes nothing the second time, and `--by <name>`, the agent's
  folder name, tells the user's history who wrote.
- When what it writes grows — trades, prices, events — it keeps them in a
  database of its own. Either the page asks it (see A database the page
  reads), or it lies outside the workspace and the agent writes into the
  app only the files its views show, computed from it.
- `artidir check agents/<name> --strict` reports a card's mistakes.

## A notebook

Documents a person reads and that keep growing — a study for each product,
a review each week — go in a notebook: an app made from the `notebook`
template, as `artidir scaffold notebook apps/<name> --name "<Name>"`. The
first section of its `README.md` is its brief, which it shows above its
files; below it, say what goes where in `data/`.

- Put each note, study, or page anywhere in its `data/`, and name it by its
  day, as `data/notes/2026-10-13-subject.md`: the notebook lists every file
  under its day, newest first.
- Add each file through the door, by its Ref:
  `artidir put main:apps/<name>/data/<file> --create --by <agent>`, so
  history keeps it and names who wrote it. Never replace or delete a file
  you did not write.
- A page stands alone: its styles, scripts, and images inside it, and no
  remote font or script, which the sandbox blocks.
