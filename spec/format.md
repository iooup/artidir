# Arti v2 format

This file owns the portable content format: what an artifact is, what an app
may do, the optional `arti.json` manifest, portable paths, patterns, and
validation. The JSON Schema is
[`schemas/arti.v2.schema.json`](schemas/arti.v2.schema.json); where this
prose and the schema disagree, fix both. Decision:
[18. Apps](../docs/decisions.md#18-apps).

## 1. Artifacts

Any file or folder inside a mounted source is an **artifact**.

| Kind | Defined by | Opens as |
|---|---|---|
| file | Any regular file | A built-in viewer chosen by extension ([`rendering.md`](rendering.md)) |
| folder | A directory that is not an app | Grid or list |
| app | A directory that contains its entry file: `app.html`, or the `entry` its valid manifest names | Its entry as a guest ([`bridge.md`](bridge.md)) |

- No manifest is needed. A folder with `app.html` is an app; a folder with
  `arti.json` and no entry is a folder with a name and an icon.
- A folder whose valid manifest holds `agent` is an **agent folder**: still a
  folder, whose manifest is the card of an agent that writes files in apps
  (§3.1).
- An **app folder is one instance holding one working set**. A second board or
  journal is a second folder, copied from the first. An app does not create
  instances of itself at run time.
- An app inside another app's folder is its own app with its own contract.
  The outer app can read its files, and write them only where they lie under
  the outer app's `data/`.

## 2. What an app may do

An app's contract is three rules. Nothing in a manifest adds to them.

1. **It reads its own folder**: every non-hidden file in the app folder and
   below. It also reads the folders the user chose for it: for each folder
   its manifest asks for by name (§3.3), the one folder the user bound to
   that name, and everything below it. Its page runs read-only statements
   on the databases its manifest names (§3.11): one in its own `data/`,
   and one of another program's once the user chose the file. And its page
   reads the list the user gave it (§3.6), as the core computes it, and
   none of the files the list was read from.
2. **It writes only inside `data/`** in its folder: it creates files
   (no-clobber; `data/` and folders inside it are created as needed, down to
   `DataMaxDepth`), replaces them (digest-guarded), and deletes them (with
   the base revision it read,
   [`refs-and-storage.md` §5.5](refs-and-storage.md#55-delete)). It never writes
   anything of its own outside `data/` — not its entry, `arti.json`, its
   schemas, or its authoring sources — and nothing in a database, one in
   its own `data/` included (§3.11). Beyond its folder it writes only in a
   folder it asked to write in and the user let it (§3.3).
   - A file whose name ends in `.json` MUST be valid UTF-8 JSON when written,
     and MUST satisfy the schema mapped to it (§8) and the shape the
     manifest names for it (§3.5).
   - Any other file is stored as given, text or binary, up to
     `WriteMaxBytes`.
   - `data/` holds at most `DataMaxFiles` files ([`limits.md`](limits.md)).
3. **Nothing else**: no other folder, no other source, and no network unless
   the user consents to the host names the manifest requests (§4).

The capability that enforces this is in
[`capabilities.md` §4](capabilities.md#4-app-contracts).

## 3. Manifest (optional)

`arti.json` is the only reserved portable filename. Every field is optional
except `arti`.

```jsonc
{
  "arti": 2,                      // REQUIRED when the file exists; only 2 is read
  "name": "Habits",               // display text, untrusted; default: the folder name
  "desc": "One tap a day",        // display text, untrusted
  "icon": "flame",                // one of ≤ 64 portable names (`artidir contract icons`); unknown → default icon
  "accent": "#e39a68",            // #rgb or #rrggbb; anything else is ignored
  "tags": ["daily"],              // ≤ 32 strings, each ≤ 64 characters
  "entry": "app.html",            // default app.html; no index.html fallback
  "schemas": {                    // pattern relative to data/ → schema file (§8)
    "log.json": "schemas/log.v1.json",
    "cards/*.json": "schemas/card.v1.json"
  },
  "network": ["api.example.com"], // host names the app asks to reach (§4)
  "folders": {                    // folders the app asks to read, by its own names (§3.3)
    "labs": { "desc": "The labs to show on one page", "suggest": "main:apps" }
  },
  "databases": {                  // SQLite databases its page queries (§3.11)
    "readings": { "file": "readings.db" }
  },
  "tile": { "file": "status.json" },            // one line, one count, and the icon's shape, from what the app holds now (§3.4)
  "drawing": [{ "d": "M36 86A28 28 0 0 1 92 86Z" }], // its icon's own picture (§3.10)
  "outbox": { "folder": "outbox", "receipts": "receipts.json" }, // what the user asks of its agents (§3.5)
  "waiting": { "file": "waiting.json" },        // what its agents wait for from the user (§3.5)
  "inbox": { "folder": "inbox", "desc": "Something to do" }, // the text it takes from the user's other apps (§3.8)
  "catalog": { "waiting": { "desc": "The questions to show on one page" } }, // lists its page asks to read (§3.6)
  "keys": { "summaries": { "host": "api.example.com", "desc": "To summarize a note" } }, // keys it asks to use at its hosts (§3.9)
  "sort": "modified",             // folders: name | modified | kind; default modified
  "agent": { "fills": ["main:apps/habits/data"] } // folders: an agent's card (§3.1)
}
```

- Presentation fields (`name`, `desc`, `icon`, `accent`, `tags`) are untrusted
  text. They decorate; they never widen, narrow, or hide anything.
- `accent` is never passed to a stylesheet as text. The shell parses it,
  clamps contrast per theme, and re-emits numeric channels; otherwise it uses
  a stable tone derived from the Ref.
- `schemas` can only narrow what an app may write. `network` is a request
  that only the user's consent grants, each of `folders` is a request
  that only the user's choice of a folder grants, each of `databases`
  that names no file of the app's own is a request that only the user's
  choice of a file grants, each of `catalog` is
  a request that only the user's grant to the app grants, and each of
  `keys` is a request that only the user's binding of a key grants.
- `tile`, `outbox`, `waiting`, and `inbox` name files and folders in the
  app's own `data/`. They describe what those files are for and grant
  nothing; `outbox` and `waiting` narrow what may be written to the files
  they name, as a schema does, and `waiting.answers` who may write an
  answer (§3.5). `inbox` narrows nothing (§3.8).
- `drawing` is a picture in numbers (§3.10). It decorates, as the
  presentation fields do.
- `sort` is the order a host shows a folder's entries in: by name, by
  kind, or the most recently modified first. A host may let the user
  choose another order for a while; that choice writes nothing.
- Fields that do not apply are inert: app fields on a folder, `sort` and
  `agent` on an app, and names this format gives no meaning (`type`, `data`,
  `live`, `protocol`, `include`, `exclude`, `views`, `view`, `bridge`,
  `source`) report the advisory `field_inert` and grant nothing.
- Unknown fields MUST be ignored by readers and preserved by any host
  rewrite. The core rewrites no existing manifest; only `scaffold` and app
  creation write new ones.

### 3.1 Agent cards

A folder's manifest may describe an **agent**: a script, a coding agent, a
scheduled routine, or a provider's product that writes files in apps. artidir
shows the card and runs nothing
([decision 33](../docs/decisions.md#33-agents-and-their-cards)).

```jsonc
{
  "arti": 2,
  "name": "Bank import",
  "icon": "money",
  "agent": {
    "fills": [                      // REQUIRED: 1 to 32 Refs of the files or folders it writes
      "main:apps/budget/data/inbox",
      { "ref": "main:apps/budget/data/months", "expect": "P31D" } // a Ref with a rhythm of its own
    ],
    "expect": "P1D",                // the longest it lets pass between writes; without it, it works on request
    "where": "this-mac",            // this-mac | cloud | provider
    "runner": "launchd script",     // what runs it, display text, ≤ 200 characters
    "uses": ["Gmail"]               // services it uses, MCP servers among them: ≤ 32 strings, each ≤ 64 characters
  }
}
```

- Each entry of `fills` is a Ref
  ([`refs-and-storage.md` §2](refs-and-storage.md#2-refs)) whose rel is
  not a source's root, or an object `{ "ref", "expect"? }` with such a Ref
  as `ref`. It names a file or a folder in any app or folder, and it is a
  claim shown to the user that reaches nothing.
- Each fill is held to an expectation: its own `expect` when it has one,
  otherwise the card's. A fill that changes more slowly than the rest — a
  weekly report beside a status written each hour — says so with its own
  `expect`, which may also hold a fill of a card that has none. An agent is
  late when any fill it holds to an expectation is
  ([`api.md` §3](api.md#3-methods)).
- `expect`, the card's or a fill's, is an ISO 8601 duration: weeks alone (`P1W`), or days, hours,
  and minutes (`P1D`, `PT6H`, `P1DT12H`, `PT30M`), each a number of one
  to four digits, in total from one minute to 366 days. Years, months,
  seconds, and fractions are not accepted: a month has no fixed length.
- Every field is untrusted text that decorates and grants nothing. Unknown
  members of `agent`, and of a fill given as an object, are ignored and
  preserved, as the manifest's are.
- On an app `agent` is inert (`field_inert`). The folder that holds a card
  stays a folder (§1); anything else in it — the agent's instructions, its
  runner, its runs — is the agent's own.
- `artifact.inspect` of an app lists the cards that fill it
  ([`api.md` §3](api.md#3-methods)).

### 3.2 Run records

An agent may record each of its runs in `runs/`, directly inside the folder
that holds its card: one JSON file per run, created once and never
replaced. artidir reads the newest to show how the agent's last runs went,
and writes none
([decision 33](../docs/decisions.md#33-agents-and-their-cards)).
Its schema is [`schemas/run.v1.schema.json`](schemas/run.v1.schema.json);
[`examples/runs/`](examples/runs/README.md) holds records that are valid and
records that are not, by the schema or by a rule below it cannot state.

```jsonc
// agents/options/runs/20261006T201504Z-eod.json
{
  "version": 1,                           // REQUIRED
  "start": "2026-10-06T16:15:04-04:00",   // REQUIRED: RFC 3339 with an offset, by the agent's own clock
  "end": "2026-10-06T16:15:32-04:00",     // REQUIRED: when it ended, not before start
  "outcome": "ok",                        // REQUIRED: ok | failed | interrupted
  "job": "eod",                           // which of its tasks ran: display text, ≤ 64 characters
  "note": "Closed 2, 3 still open",       // one line for the user: ≤ 500 characters
  "steps": [                              // what it did, in order: ≤ 64
    { "step": "Statistics", "ok": true, "note": "2 opened, 2 closed" } // step ≤ 200 characters, note ≤ 500
  ],
  "wrote": [                              // what it wrote: ≤ 32 Refs, each with the revision it left
    { "ref": "main:apps/options-lab/data/status.json", "revision": "sha256:…" }
  ]
}
```

- **Its name orders it.** A record's name begins with the run's start in
  UTC, `YYYYMMDDTHHMMSSZ`, and ends in `.json`, with any words between:
  `20261006T201504Z-eod.json`. A sort by name is a sort by start. A file in
  `runs/` whose name is not so formed is not a record.
- **Once, after the writes.** A run creates its record only after its
  writes succeed, as a new file that replaces none: on disk, by the
  runner, or from a chat through `arti_create` once Settings › Agents lets
  the agent add files in that `runs/` folder
  ([`mcp.md` §2](mcp.md#2-grants)). `artidir put` writes only in an app's
  `data/` and cannot write one. An agent prunes its own old records;
  artidir deletes none.
- **`outcome`.** `ok`: the run did its task. `failed`: it stopped on an
  error. `interrupted`: it stopped part way, at a step that is not safe to
  run twice, and waits for the user rather than run it again by itself.
- **Valid.** A record is valid when it is a JSON object of at most
  `AgentRunMaxBytes` ([`limits.md`](limits.md)) with `version` 1, a `start`
  and an `end` that are RFC 3339 times with an offset, `end` not before
  `start`, and an `outcome` of the three, and when every member it has of
  those above is as described. Unknown members are ignored. A record that
  is not valid shows as one artidir cannot read.
- Every field is untrusted text that describes and grants nothing; `wrote`
  is a claim, as `fills` is. A run record does not stand in for a write:
  a fill's time is still its newest file's.
- An agent need not keep records; one that keeps none shows as before.

### 3.3 Folders

An app's manifest may ask for folders beyond its own
([decision 38](../docs/decisions.md#38-app-folders)).

```jsonc
"folders": {
  "labs":   { "desc": "The labs to show on one page", "suggest": "main:apps" },
  "notes":  { "desc": "Notes to tag", "write": true }
}
```

- Each member is one **request**. Its name, `^[a-z][a-z0-9-]{0,31}$`, is
  the app's own word for the folder and the only way its code names it
  ([`bridge.md` §4](bridge.md#4-tools)). At most `FoldersMax` requests
  ([`limits.md`](limits.md)).
- `desc`, at most 200 characters, says what the app wants the folder for.
  It is untrusted display text.
- `suggest` is a Ref below a source's root that the question offers first.
  It is a hint: the user may choose any folder, and a Ref that names
  nothing on this machine is not offered.
- `write`, when it is `true`, asks to write there as well. The user answers
  for it apart from the reading, and may let the app read alone. Where they
  let it write, the app creates, replaces, and deletes files there, within
  [`capabilities.md` §4](capabilities.md#4-app-contracts). A request that
  comes to ask for it keeps its folder, reads it as before, and is asked for
  the rest; one that stops asking ends the answer.
- Other members of a request are ignored, as unknown fields are.
- A request grants nothing. The user **binds** its name to one folder of a
  mounted source, in a machine-local record keyed by the app's Ref and the
  name ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
  The record never travels with a copied folder, nor passes to another
  folder made later at the app's Ref, and a valid manifest that stops
  asking for a name ends its binding; one that is missing or not valid
  ends none.
- With a binding, the app reads and lists the bound folder and everything
  below it, hears when it changes, and asks the desktop app to open a file
  there in a tab, where the user may edit it.
- The app never learns where the folder is: it names the request, and
  rels below the folder.
- In MCP Apps hosts a request is never granted: a view there runs under
  the shared `mcp` capability rather than its app's contract
  ([`mcp.md` §4](mcp.md#4-mcp-apps-resources)).

### 3.4 The tile

An app's manifest may name one line of what the app holds now, for a
window to show where it shows the app
([decision 46](../docs/decisions.md#46-tile-and-outbox)),
and a shape its icon is drawn in from what it holds
([decision 58](../docs/decisions.md#58-app-icons)).

```jsonc
"tile": { "file": "status.json", "line": "/line", "count": "/count", "shape": "rings", "values": "/values" }
```

- `file` is a JSON file in the app's `data/`: a path relative to `data/`
  (§5), as the keys of `schemas` are, whose name ends in `.json`. The page
  or a producer writes it as it writes any other file.
- `line`, `count`, and `values` are JSON Pointers
  ([RFC 6901](https://www.rfc-editor.org/rfc/rfc6901)) into that file, each
  at most 256 characters. Without them they are `/line`, `/count`, and
  `/values`.
- The **line** is the string `line` names: one line of untrusted text. A
  reader makes each run of white space and control characters one space,
  drops the other characters that move or hide text
  ([`cli.md` §2](cli.md#2-reports)), trims it, and cuts it at
  `TileLineMaxChars` ([`limits.md`](limits.md)). What is then empty is no
  line.
- The **count** is the whole number `count` names, 0 or more, or the length
  of the array it names. One above `TileCountMax` is given as
  `TileCountMax`.
- `shape` is one of the names below, which `core.contract` lists: how the
  icon of an app without a drawing of its own (§3.10) is drawn. The icon of
  an app that names none, or a name this format does not know, is its
  `icon`'s glyph.
- The **values** are the array `values` names, one for each part of the
  shape, in the order the shape draws them. Each is a number from 0 to 1,
  or from -1 in `bars`; `null`, a place kept for what has not come yet; or
  `{ "value": 0.6, "new": true }`, a number that is new or waits for the
  user. A number outside is drawn as the nearest inside, and a list longer
  than the shape draws gives its last. An empty list draws the shape with
  nothing in it yet. A list that holds anything else draws nothing, and
  the icon is the glyph.

  | Shape | Draws | A value is | At most |
  |---|---|---|---|
  | `bars` | A bar each, side by side, up or down from a line in the middle | how tall it is, down below 0 | 7 |
  | `cells` | A cell of a honeycomb each | how brightly it is lit | 7 |
  | `curve` | A filled curve through them all | its height there | 24 |
  | `grid` | A square each, row by row | how brightly it is lit | 16 |
  | `line` | A line through them all, with a dot at the last | its height there | 24 |
  | `meters` | A track each, one under another | how much of it is filled | 4 |
  | `rings` | A ring each, the outermost first | how much of it is closed | 4 |
  | `steps` | A step each, side by side, on one floor | how high it stands | 12 |
- A tile fails nothing. A file that is missing, larger than
  `TileFileMaxBytes`, or not JSON, a pointer that names nothing, and a
  value of another type each leave the line, the count, or the values out;
  the manifest stays valid and the app writable. `artidir check` advises
  `tile_empty` when a tile gives none of them, and `tile_shape` when its
  shape is not drawn, or not as its values say (§7).
- `catalog.apps` gives an app's tile
  ([`api.md` §3](api.md#3-methods)), to a caller that may read the file;
  no other listing gives it.

### 3.5 The outbox, its receipts, and what waits

An app the user acts in asks its agents through files, and its agents ask
the user through files
([decision 46](../docs/decisions.md#46-tile-and-outbox)).
artidir carries out none of them and starts nothing when one is written:
a program the user runs does (§3.1).

```jsonc
"outbox":  { "folder": "outbox", "receipts": "receipts.json" },
"waiting": { "file": "waiting.json", "answers": "window" }
```

- `outbox.folder` is a folder in the app's `data/`, and `outbox.receipts`
  and `waiting.file` are JSON files there whose names end in `.json`: each
  a path relative to `data/` (§5). The two files lie outside the outbox
  folder and are not one file. `receipts` is optional, and each of
  `outbox` and `waiting` stands without the other.
- The three shapes below are versioned JSON Schemas of the format. Each
  allows members it does not name, which are the app's own, and its
  `status` and `kind` are closed lists: a value added later comes with a
  new `version`.

**An outbox file** is one thing the user asks of the app's agents — a
message, a run, an answer: a `.json` file directly in the outbox folder
([`schemas/outbox.v1.schema.json`](schemas/outbox.v1.schema.json)).

```json
{
  "version": 1,
  "id": "20261219t101500-k3f9",
  "at": "2026-12-19T10:15:00+03:00",
  "kind": "message",
  "text": "Run the tests again"
}
```

- `id` is the file's name without `.json`, `^[a-z0-9][a-z0-9-]{0,63}$`, so
  an id names one file. `at` is when it was asked, RFC 3339 with an
  offset. `kind` is the app's own word for what is asked,
  `^[a-z][a-z0-9-]{0,31}$`; `answer` is the format's. Every other member
  is the app's.
- The outbox folder holds its files and nothing else: a `.json` file
  directly in it. A write of any other path there — another name, a
  file below a folder in it, the folder's own path — is refused with
  `forbidden` (`detail: "read_only"`), so no folder takes the place of
  a file.
- The page creates the file once and never replaces it. It deletes the
  file once its receipt is settled, which is any status but `pending`. So
  a file has one writer, and a copy of the folder never conflicts.
- Whoever carries out an outbox acts on an `id` once. An outbox file is a
  request from whoever may write the app's `data/`; the program that
  carries it out decides what it does and bounds it.

**The receipts file** says what became of each outbox file
([`schemas/receipts.v1.schema.json`](schemas/receipts.v1.schema.json)).

```json
{
  "version": 1,
  "items": [
    { "id": "20261219t101500-k3f9", "status": "done", "at": "2026-12-19T10:15:04+03:00", "note": "12 passed" }
  ]
}
```

- Whoever carries out the outbox writes it: one item for each outbox file
  it took, the newest first, at most 200. It replaces the file under the
  revision it read ([`cli.md` §1](cli.md#1-verbs)), and names it among
  its card's `fills` (§3.1).
- It keeps an item for as long as the outbox file is there, and past that
  the newest while they fit. So an outbox file with no item has not been
  taken, and none is taken twice. While 200 outbox files have items it
  takes no more, until the page removes some.
- `status` is `pending` (taken, not finished), `done`, `failed`, `refused`
  (it will not do this), `expired` (too old when taken, or an answer to
  what no longer waits), or `unknown` (begun, and whether it finished
  cannot be told: it is never tried again). `at` is when the status was
  set. `note`, at most 500 characters, and `by`, at most 64, are untrusted
  text.

**The waiting file** lists what the app's agents wait for from the user
([`schemas/waiting.v1.schema.json`](schemas/waiting.v1.schema.json)).

```json
{
  "version": 1,
  "items": [
    {
      "id": "run-42",
      "digest": "sha256:9f2c",
      "since": "2026-12-19T10:14:00+03:00",
      "title": "Run cargo test in the project folder",
      "kind": "allow"
    }
  ]
}
```

- Its one writer is the program that waits. At most 100 items, each with an
  `id` (its own name for what it waits for), a `digest` (text that changes
  whenever what is asked changes), `since`, a one-line `title` of at most
  200 characters, and a `kind`; `detail`, at most 4,000 characters, says
  more. `id` and `digest` are at most 128 characters, and hold no
  U+0000, which would let two items' answers share a name; `since` has at
  most nine digits of a second's fraction. **An item's `id` is a key:** no
  two items in the file share one, since an answer is named by it. All of
  it is untrusted text.
- `kind` is what answer the item takes: `allow` (yes or no), `choose` (one
  of its `options`, 1 to 16 of `{ id, text }`, or several with
  `"multi": true`), `text`, or `see` (it is settled elsewhere, and is only
  shown). **An option's `id` is a key too:** no two options of an item
  share one, compared exactly as an item's are, since an answer chooses
  by it; and its `text`, at most 200 characters, is not empty, since the
  user chooses by it.
- **An item whose options break either rule cannot be read.** A write
  that holds one is refused (below). One already in the file, put there
  past every door, is still listed, with its `id`, `digest`, `since`,
  `title`, `kind`, and `detail`, but with `"unreadable": true` instead of
  its `options` and `multi`, and takes no answer: `waiting.answer`
  refuses it ([`api.md` §3](api.md#3-methods)), and so does the client's
  helper. The rest of the file is read as it is: such an item makes
  neither the file nor another item unreadable, and is counted among
  what waits, so that the user sees it and its agent rewrites it. A read
  gives the file's `state` as `valid`, by every rule but these two;
  `artidir check` judges it as a write does, and says it breaks its
  shape. An outbox file is not judged against the waiting file, for this
  item or any other: whoever may create one in the outbox can still make
  an answer to it, as to any item.
- An **answer** is an outbox file whose `kind` is `answer`. It holds the
  item's id as `item`, the `digest` the page showed, and one of `allow`
  (`true` or `false`), `choice` (the ids chosen), or `text`. Whoever
  carries it out takes as an answer only a file whose `id` is the one its
  own `item` and `digest` give (below), gives the answer only while the
  item still has that digest, and settles it `expired` otherwise.
- **An answer's id.** An answer made by `waiting.answer`
  ([`api.md` §3](api.md#3-methods)) or by the client's helper takes its id
  from what it answers: `a-`, then the first 32 lowercase hexadecimal
  digits of the SHA-256 of the item's `id`, one zero byte, and its
  `digest`, each as UTF-8 — 34 characters of the outbox id's grammar
  ([decision 47](../docs/decisions.md#47-what-waits)).
  So `run-42` at `sha256:9f2c` is `a-72449e00c33658fb97246f6bf6663dd5`,
  and `سؤال 1` at `v2` is `a-29bf18dfb2a28e8090b21c4634cda9ad`. A second
  answer to the item at that digest names the same file, and a create
  never replaces. An item is answered while the outbox holds that file or
  the receipts hold its id, since a receipt outlives its file, and an
  answer made again under an id with a receipt would never be taken. An
  item is asked again by a new digest. Whoever writes the waiting file
  MUST take an item out of it, or give it a new digest, before it settles
  the item's answer: an answered item no longer waits, and the receipts
  keep only the newest, so an item left as it was would read as
  unanswered once its receipt made room, and could be answered and
  carried out a second time.
- **An answer is a name, both ways,** whoever writes it: an answer's `id`
  MUST be the one its `item` and `digest` give, and an outbox file whose
  `id` has that form, `^a-[0-9a-f]{32}$`, MUST be of kind `answer`. A
  write that breaks either is refused with `schema_violation`, at `/id`
  or at `/kind`, with the keyword `const`.
- `waiting.answers`, when present, is `"window"`: **only a window answers
  the app**
  ([decision 47](../docs/decisions.md#47-what-waits)).
  For an app whose valid manifest says so, the core refuses the `mcp`
  and `cli` principals, with `forbidden` (`detail: "window"`,
  [`api.md` §5](api.md#5-errors)), the create, the replace, and the delete
  of an outbox file named as an answer — `file.create`, `file.write`,
  `file.delete`, and a tool's save alike, in any spelling a filesystem may
  treat as the same name. Since an answer is a name both ways (above),
  nobody but a window makes, changes, or removes an answer there,
  whatever the file holds. The shell, a device, and the app's own page
  answer as before; in an MCP Apps host a view's save arrives as
  `mcp`, so there the view says to answer in artidir. It narrows who may
  write and grants nothing: an agent the user lets change the app can
  remove it, as it can rewrite the page, and a program that writes the
  disk itself passes every door. Any other value makes the manifest
  ignored (§7), so a value this format does not know never lifts it.

For an app whose valid manifest names them, a write to an outbox file, the
receipts file, or the waiting file MUST satisfy its shape, beside the
schema the app maps to it (§8): it is refused with `schema_violation` and
the JSON Pointer of the first failure. Four rules that the JSON Schemas do
not state are held the same way:

- An outbox file's `id` is its name, and an answer's `id` is the one its
  `item` and `digest` give. A write that breaks either is refused at `/id`,
  with the keyword `const`.
- No item of the waiting file has the `id` of an earlier item. The later
  one is refused at its `/id`, with the keyword `uniqueItems`.
- No option of an item has the `id` of an earlier option of that item. The
  later one is refused at that option's `/id`, with the keyword
  `uniqueItems`.

A read is never refused. Its `state` and `artidir check` judge such a file
by its shape as they do by a schema (§7), but a read's `state` leaves the
two rules an item's options alone break to that item (above).

### 3.6 Lists a page may be given

An app's manifest may ask for one of the lists the core computes for a
window, for its page to read
([decision 47](../docs/decisions.md#47-what-waits)).

```jsonc
"catalog": {
  "waiting": { "desc": "The questions to show on one page" }
}
```

- Each member is one **request**, named by the list it asks for.
  `waiting` is the one list there is: what waits for the user in each app
  of `main:apps`, as `catalog.waiting` gives it to a window
  ([`api.md` §3](api.md#3-methods)), without who answered. A name this
  format does not know is ignored, and so are other members of a request.
- `desc`, at most 200 characters, says what the app wants the list for.
  It is untrusted display text.
- A request grants nothing. The user gives a list to the app on this
  machine, in the desktop shell, and the record of it never travels with
  a copied folder, nor passes to another folder made later at the app's
  Ref ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
- The page then reads the list with the bridge's `arti_waiting`
  ([`bridge.md` §4](bridge.md#4-tools)), in the desktop host alone: an
  MCP Apps host never offers it, and a guest a device opens holds none.
  It reads every app's questions and gives no answer: the page answers
  only in its own `data/`, as any page does.

### 3.7 Web storage

A page that uses `localStorage` keeps each key as a file in its app's
`data/storage/`, through the storage layer the host injects
([`rendering.md` §2](rendering.md#2-host-injections),
[decision 55](../docs/decisions.md#55-web-storage)).
They are ordinary data files: an agent, a script, or `artidir put` reads
and writes them as any other, and the page hears the change.

```text
data/storage/
  theme.txt            localStorage.setItem("theme", "dark")
  todos.json           localStorage.setItem("todos", '[{"t":"milk"}]')
  ~54heme.txt          localStorage.setItem("Theme", "light")
```

- **The file's form follows the value.** A value that is JSON, as the
  core reads JSON, is `<name>.json` and holds the value's exact text; any
  other value is `<name>.txt` and holds it as UTF-8. Both hold the string
  the page set, byte for byte. A value `JSON.parse` takes and the core
  does not (a lone surrogate, a number out of range) is `.txt`.
- **The name follows the key.** Each character of the key in `[a-z0-9_-]`,
  and `.` anywhere but first, stays as it is; every other byte of the key's
  UTF-8 is `~` and two lowercase hexadecimal digits; the empty key is `~`.
  A name holds only lowercase ASCII letters, digits, `.`, `_`, `-`, and
  `~`, so no two keys meet in one name where a filesystem folds case or
  Unicode forms. A key whose file name would pass `SegmentMaxBytes`, or
  that is not well-formed Unicode, is not stored: `setItem` throws
  `QuotaExceededError`.
- **Only a canonical name is a key's.** A file there is a key's when its
  name ends in `.json` or `.txt` and what comes before is the name its key
  is given: `Theme.json`, `~4E.txt`, and `~61.txt` are no key's. Other
  files, folders, and links there are left alone and never read as keys.
- **One value for a key.** When both `<name>.json` and `<name>.txt` are
  there, the one modified later holds the key, `.json` on a tie; the page
  removes the other at its next write of that key. A page that changes a
  value's form saves the new file before it removes the old.
- **A bound.** A store holds at most `StorageMaxBytes` of keys and values,
  counted as UTF-8, and `StorageMaxKeys` keys
  ([`limits.md`](limits.md)); a `setItem` past either throws
  `QuotaExceededError` and changes nothing. When the folder holds more,
  the page is given the files in name order up to the bounds — in an MCP
  Apps host, up to `MCPReadMaxBytes`, as much as one read there carries —
  and told it was given part; the layer then reads the rest. A key it was
  not given reads `null` until then, and a value the page writes for it
  replaces the file.
- **Who reads and writes.** The values reach the page as its entry is
  composed, read under the reader's grants; a page whose store could not
  be read, a lone page, and an app that may not write keep their values
  in memory while the page is open and save nothing. A lone page becomes
  an app by `app.create`'s `from` or `artidir adopt`
  ([decision 55](../docs/decisions.md#55-web-storage)). A page saves each
  key with `arti_save { text }` and removes it with `arti_delete`, under
  the revision it holds; on a conflict its value wins for that key, and
  history keeps what it replaced. `sessionStorage` keeps its keys in
  memory and writes no file.

### 3.8 What an app takes

An app's manifest may say that it takes text from the user's other apps,
and where
([decision 52](../docs/decisions.md#52-sending-between-apps)).

```jsonc
"inbox": { "folder": "inbox", "ext": "txt", "desc": "Something to do" }
```

- `folder` names a folder directly in the app's `data/`, by one segment:
  a path relative to `data/` (§5) without a `/`. It is not the outbox
  folder (§3.5), in any spelling a filesystem may treat as the same, where
  a text file is no outbox file.
- `ext` is `txt` or `md`, and `txt` when it is left out: the extension of
  each file taken.
- `desc`, at most 200 characters, says what the app takes. It is
  untrusted display text, which a reader shows on one line, as a tile's
  line (§3.4).
- **It grants nothing and narrows nothing.** It says what the folder is
  for. Whoever may create, replace, or delete in the app's `data/` may do
  so there, as before, and nothing else may.
- **A thing taken is one text file** in that folder, UTF-8, word for
  word, with no envelope. The app's page, or an agent that fills the app,
  reads the folder, makes of each file what the app keeps, and removes
  the file, all in the app's own `data/`: a page with `artidir.remove`,
  an agent over MCP with `arti_delete`, and an agent the command line
  runs with `artidir delete --base`, each with the revision it read.
- Every word in such a file is untrusted, and is data: a page shows it as
  text, and an agent reads it as it reads an outbox file, never as an
  instruction. A Ref written in it is text, and lets nobody read what it
  names. The file carries no sender: any writer could write one, and
  history names who did.
- An agent creates such a file with `artidir put --create` or its file
  tools, under the grants it has, and finds the folder from the
  manifest.
- A window sends with `inbox.send`
  ([`api.md` §3](api.md#3-methods)), which names each file by the time
  in UTC and the `ext`, `YYYYMMDD-HHMMSS.txt`, and by the first free
  suffix, `-2`, `-3`, when that name is taken; `catalog.apps` gives each
  app's folder, its `desc`, and whether the caller may send there. A file
  an agent or a person makes there may have any name the folder takes, so
  a reader orders the files by their names or their times as it likes and
  depends on neither.

### 3.9 Keys

An app's manifest may ask to use a key the user named, at one of its own
hosts
([decision 53](../docs/decisions.md#53-keys)).

```jsonc
"network": ["api.example.com"],
"keys": {
  "summaries": { "host": "api.example.com", "desc": "To summarize a note" }
}
```

- Each member is one **request**. Its name has a folder request's
  grammar (§3.3), `^[a-z][a-z0-9-]{0,31}$`, and is the app's own word for
  the key and the only way its code names it. At most `KeysMaxPerApp`
  requests ([`limits.md`](limits.md)).
- `host` is required, and is one of the app's own `network` hosts (§4),
  as written there. A key adds a credential and no reach: a request for
  a host `network` does not list makes the manifest invalid.
- `desc`, at most 200 characters, says what the app wants the key for.
  It is untrusted display text.
- Other members of a request are ignored, as unknown fields are.
- A request grants nothing. The user binds one of the keys they named
  with `artidir-keys`, one bound to that same host, to the request's
  name, in the desktop shell, in a machine-local record held for the
  app's folder
  ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
  The record never travels with a copied folder, nor passes to another
  folder made later at the app's Ref. A valid manifest that stops asking
  for the name, or asks for it at another host, ends the binding; one
  that is missing or not valid ends none.
- With a binding, and while the user's consent to the app's exact list
  of hosts holds, the page sends a request to that host with the key
  through the bridge's `arti_send`
  ([`bridge.md` §4](bridge.md#4-tools)), in the desktop host alone: it
  starts `artidir-keys send` for it, and the page is never given the key
  nor the user's name for it. The program withholds an answer that
  holds the key's own text, and not one that holds it in another form,
  in part, encoded, or escaped, which a service that echoes what it is
  sent may give back
  ([`keys/README.md`](../keys/README.md#send)): a binding is to a host
  the user trusts with the key. Whatever the key may spend or change at
  its host, the app may, for as long as it stays bound.
- An MCP Apps host never offers it, where an app has no network, and a
  guest a device opens holds no key, as it holds no consented host.

### 3.10 The drawing

An app's manifest may hold its icon's own drawing
([decision 58](../docs/decisions.md#58-app-icons)):
the picture that says what the app is for. A window draws it on the icon's
glass, in the app's `accent`, wherever it shows the app.

```jsonc
"tile": { "file": "today.json" },
"drawing": [                                              // the first is at the back
  { "d": "M36 86A28 28 0 0 1 92 86Z" },                   // a sun, filled, lit
  { "d": "M8 95H120", "line": 7, "light": "dim" },        // the horizon, a line 7 wide
  { "d": "M64 45V29", "line": 10, "value": 0 }            // a ray, lit by the first of the tile's values
]
```

- A drawing is a list of 1 to 32 **parts**, each drawn over those before
  it, in a square 128 wide whose origin is its top left corner. The icon's
  rounded plate cuts what runs off it.
- `d` is required: a path as SVG 2 writes one, with any of its commands. It
  begins with a move. Each number in it is at most 1,000 from 0, and the
  paths of a drawing hold at most 8,000 characters together.
- `line` is the width of a line drawn along the path, above 0 and at most
  64, its ends and its corners round. Without it the path is filled, by the
  nonzero rule.
- `light` is how the part is lit:

  | `light` | The part is |
  |---|---|
  | `lit`, the default | in the app's accent |
  | `dim` | in the accent, at half its light |
  | `amber` | the one point the picture turns on |
  | `cut` | cut into the glass, unlit |
  | `clear` | taken out of the parts under it, so the glass shows |

- `value`, from 0 to 31, names one of the values the app's `tile` gives
  (§3.4, `values`), by its place in the list, the first 0. A number above
  0 lights the part, at 0.35 plus 0.65 of the number, so 1 lights it whole;
  `null`, or 0 and under, leaves it cut into the glass; and one marked `new` makes it
  amber. Until the tile gives that value, the part is as `light` says. A
  `clear` part stays clear.
- An app's icon is its drawing; without one, its tile's shape (§3.4);
  without either, its `icon`'s glyph.
- A drawing fails nothing. One with anything else in it is no drawing: the
  manifest stays valid, the app writable, and the icon what it is without
  one. The advisory `drawing_invalid` points to what is wrong, and `artidir
  check` advises `drawing_value` at the first part whose value the tile does
  not give (§7). Other members of a part are ignored.
- `catalog.apps` gives the drawing as it is lit now
  ([`api.md` §3](api.md#3-methods)), each path as absolute moves, lines, and
  cubic curves alone.

### 3.11 Databases

An app's manifest may name the SQLite databases its page reads
([decision 61](../docs/decisions.md#61-databases-an-app-reads)). An app
that names none is an app over files, as any other.

```jsonc
"databases": {
  "readings": { "file": "readings.db", "desc": "What the sensors wrote" },
  "ledger":   { "suggest": "home:lab/ledger.db", "desc": "The lab's own records" }
}
```

- Each member is one **request**, with a folder request's grammar and
  bounds for its name and `desc` (§3.3). At most `DatabasesMax` requests
  ([`limits.md`](limits.md)).
- **One of the app's own** has `file`, a path in the app's `data/` (§5).
  The app reads its own folder, so this asks the user nothing. The file
  may not exist yet: the program that fills the app makes it.
- **One of another program's** has no `file`. The user binds its name to
  one SQLite 3 file of a mounted source, in a record held as a folder's
  binding is (§3.3); until then it grants nothing. `suggest`, a Ref to a
  file, is offered first, as a folder's is. To bind a file elsewhere, the
  user mounts its folder first. A request with both `file` and `suggest`
  is an error.
- The page runs read-only statements on either kind
  ([`bridge.md` §4](bridge.md#4-tools)) and hears when it changes. It
  never learns where a bound file is or what it is called, and a binding
  gives none of the file's bytes to `arti_read`.
- **The page writes in neither.** `arti_save` and `arti_delete` of a
  database of the app's own, or of a file SQLite keeps beside it (its name
  and `-wal`, `-shm`, or `-journal`), are refused: a program fills it. A
  page that keeps what the user types keeps it in files, as any app does.
  Nor does a page reach a database through a folder it may write in
  ([`capabilities.md` §4](capabilities.md#4-app-contracts)).
- artidir writes nothing in a database, checks no schema of it, keeps no
  history of it, and gives no revision for it: InitialState does not list
  one among the app's files.
- Its app's `README.md` SHOULD say which tables and columns the page needs:
  a change to them breaks the page.
- An MCP Apps host runs none of these statements, and a guest of the past
  reads no database, since nothing keeps what one held.

## 4. Network

- `network` lists at most `NetworkMaxDomains` host names — lowercase, no
  scheme, port, path, or wildcard.
- The desktop shell asks the user the first time the app opens after the
  list appears or changes, naming each host. The answer is a machine-local
  consent record keyed by the app's Ref and the exact list
  ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
  It never travels with a copied folder, nor passes to another folder
  made later at the app's Ref.
- With consent, the guest's CSP adds `https://<host>` and `wss://<host>` for
  each host to `connect-src`, and `https://<host>` to `img-src`
  ([`rendering.md` §2](rendering.md#2-host-injections)): the app connects to
  the host, and shows images from it. Nothing else changes: scripts, styles,
  fonts, and media still come only from the app itself.
- Consent lets a request leave; the host decides whether the page may read
  the answer. A guest's origin is opaque, so its requests carry
  `Origin: null`, and `fetch` reads an answer only when the answer allows
  that origin (`Access-Control-Allow-Origin: *` or `null`). Without it the
  request still arrives, and the page gets a `TypeError` that does not say
  why. An image shows without it, though a canvas that drew it cannot be
  read. Data from a host that allows no such origin comes in through a
  program outside the page, which writes it into the app's `data/`
  ([decision 34](../docs/decisions.md#34-outside-writers)).
- Without consent, or after it is revoked, the app runs with no network.
- In MCP Apps hosts the app has no network, images included: `artidir mcp`
  declares no
  `connectDomains`, because a view there runs under the shared `mcp`
  capability rather than its app's contract
  ([`mcp.md` §4](mcp.md#4-mcp-apps-resources)).

## 5. Portable relative paths

A portable relative path (a *rel*) MUST:

- use `/` as separator, with no leading `/`, no trailing `/`, and no empty
  segments;
- contain no `.` or `..` segments;
- contain no backslash, no NUL or other C0 control characters, and no segment
  beginning with `.` (hidden segments are neither listed nor addressable);
- be at most `RelMaxBytes` bytes with segments of at most `SegmentMaxBytes`
  bytes ([`limits.md`](limits.md)).

Rels are compared byte-for-byte. The core does not apply Unicode
normalization to identities; it uses the bytes the filesystem returns. On
filesystems that ignore case or normalization (APFS), two rels can name one
file; authority accounts for that
([`capabilities.md` §2](capabilities.md#2-check)).

## 6. Patterns

Patterns appear in the keys of `schemas` and in `arti_list` globs. The
grammar is deliberately small:

| Token | Matches |
|---|---|
| `*` | any run of characters within one segment |
| `**` | zero or more whole segments (only as a whole segment) |
| `?` | exactly one character within a segment |

- `schemas` keys match rels relative to the app's `data/` folder.
- A pattern's literal parts follow the rules of §5 — no leading or
  trailing `/`, no empty, `.`, `..`, or hidden segments, no backslash or
  control characters — so a pattern names only what a Ref can. It may be
  longer than a rel, up to `PatternMaxBytes`.
- A pattern is matched against a rel relative to the folder it applies to;
  only `**` alone matches that folder itself.
- `{` and `}` are reserved: a pattern that contains either is malformed.
  A literal name built by the core (a protected name, an app's entry) has
  no grammar and may contain them.
  Two keys replace an alternative
  ([decision 18](../docs/decisions.md#18-apps)).
- Malformed syntax makes the manifest invalid (§7).
- Patterns are compiled once per manifest revision by `core/scope`, to
  matchers that run in time linear in the rel's length.

## 7. Validation

A manifest is **valid**, **absent**, or **ignored**. An ignored manifest
leaves a folder exactly as if it had none, and it leaves an app
**read-only**: without a trustworthy `schemas` map, writes fail closed. Issue
codes appear in the inspector and in `artidir check`. The inspector lists each
issue's code, severity, and pointer in fixed text: manifest text is
untrusted, so a pointer shows a known field and array positions and stops at
the first key the manifest chose (`/schemas/…`).

| Condition | Result |
|---|---|
| File is not valid JSON, or not an object, or names a member twice (at the top, in `schemas`, in `folders`, `databases`, or one of their requests, in `agent`, in `tile`, `outbox`, `waiting`, or `inbox`, in `catalog` or one of its requests, or in `keys` or one of its requests: readers disagree on which value wins) | ignored, `manifest_json_invalid` |
| `arti.json` is a symbolic link, a folder, or a special file | ignored, `manifest_json_invalid`; the core reads only the folder's own regular file and never follows a link |
| `arti` missing or not 2 | ignored, `manifest_version_unsupported` |
| Size or count cap exceeded | ignored, with the code in [`limits.md`](limits.md) |
| A path violates §5 (`tile.file`, `outbox.folder`, `outbox.receipts`, `waiting.file`, `inbox.folder`, and a database's `file` among them), or an entry of `agent.fills` (§3.1) or a request's `suggest` (§3.3, §3.11) is not a Ref below a source's root | ignored, `path_invalid` |
| A pattern violates §6 | ignored, `pattern_invalid` |
| A `network` entry is not a host name | ignored, `network_invalid` |
| A field has the wrong type or breaks a bound of [`schemas/arti.v2.schema.json`](schemas/arti.v2.schema.json) (`name` longer than 200 characters, more than 32 `tags` or one longer than 64 characters, `sort` not one of its values, `schemas` not an object, `accent` not a string, `agent` not an object or without `fills`, more than 32 `fills` or `uses`, `expect` outside §3.1, `where` not one of its values, `folders` or one of its requests not an object, a request's name outside §3.3, its `desc` not a string or longer than 200 characters, `databases` or one of its requests likewise, a database request with both `file` and `suggest`, `tile`, `outbox`, `waiting`, or `inbox` not an object or without its `file` or `folder`, a `file` or `receipts` whose name does not end in `.json`, a `line`, `count`, or `values` that is not a JSON Pointer of at most 256 characters, a `shape` not a string or longer than 64 characters, `receipts` or `waiting.file` inside the outbox folder, or the two naming one file, `waiting.answers` other than `"window"`, an `inbox.folder` of more than one segment or that is the outbox folder, an `inbox.ext` other than `txt` or `md`, an `inbox.desc` not a string or longer than 200 characters, `catalog` or one of its requests not an object, a list request's `desc` not a string or longer than 200 characters, `keys` or one of its requests not an object, a key request's name outside §3.9, its `host` missing, not a host, or not one of `network`'s, its `desc` not a string or longer than 200 characters) | ignored, `field_invalid` |
| A field that does not apply, or a name this format gives no meaning | not an error; inert, advisory `field_inert` |
| A `drawing` with anything in it that is not §3.10's | not an error; advisory `drawing_invalid`, at the member that is wrong, such as `/drawing/2/d`: the icon is what it is without a drawing |
| A part of a `drawing` names a value the app's tile does not give (§3.10) | not an error; advisory `drawing_value`, at the first such part's `value`: the part is as its `light` says |
| A `schemas` file is missing, invalid, or inside `data/` (in any spelling: its first segment folds to `data`) | not an error; the files it maps are read-only, warning `schema_unavailable` |
| A file in `data/` does not satisfy its schema, or the shape the manifest names for it (§3.5) | not an error; `artidir check` warns `data_schema_mismatch`, at the `schemas` key or at `/outbox/folder`, `/outbox/receipts`, or `/waiting/file`; reads still work |
| A `tile` gives no line, no count, and nothing to draw (§3.4) | not an error; advisory `tile_empty`: its file is missing, too large, or not JSON, or its pointers name no string, no number or array, and no values |
| A `tile`'s `shape` is not one of §3.4's, or its values draw nothing or lie outside what the shape draws | not an error; advisory `tile_shape`, at `/tile/shape` or `/tile/values`: the icon is the glyph, or a value is drawn as the nearest the shape draws |
| The entry references a relative or remote URL (`src`, `href` other than `#…`, CSS `url()` or `@import`, except `data:` and `blob:`, and except the `src` of an `<img>` at `https://<host>` for a host in `network`, which the policy shows once the user consents, §4); inside a `<script>` element only a quoted value counts (`img.src = "bg.png"`), as script names a URL only in a string, so code such as `const src = D.src` is not one | not an error; warning `entry_not_self_contained` ([`rendering.md` §4](rendering.md#4-authoring-and-bundling)) |
| The entry loads a script or a stylesheet from a URL that is not `data:` or `blob:`: a `<script src>`, a `<link>` whose `rel` names `stylesheet`, or an `@import` | not an error; warning `external_code`, one for each URL, once each, in the order the entry names them, at most `ExternalCodeMax`, with the URL in `url`, as the entry gave it, cut at `ExternalCodeUrlMaxBytes`: the policy loads none of them. Download each and put it in the page, inline, and the page needs nothing else ([decision 55](../docs/decisions.md#55-web-storage)). Such a URL is also one `entry_not_self_contained` counts, and an `https:` one names a host for `network_not_declared`, though no host `network` lists lets a script or a stylesheet load |
| The entry mentions `ui/message` or `ui/update-model-context` | not an error; advisory `talks_to_model`: in an MCP Apps host the app can address the model ([`mcp.md` §6](mcp.md#6-security)) |
| The entry uses `indexedDB`, `document.cookie`, or `caches.open(` | not an error; warning `uses_web_storage`: each throws in the page, so the app fails while loading, and what a worker may put in Cache Storage ends with it; keep state in `localStorage`, whose keys the storage layer keeps as files (§3.7), or in `data/` with `artidir.save` |
| The entry calls `alert(`, `confirm(`, or `prompt(` | not an error; warning `uses_modal_dialog`: modal dialogs are blocked in the sandbox; show an in-page dialog |
| The entry navigates or submits: `window.open`, `target="_blank"`, a `<form>` with `action`, or an assignment to `location` | not an error; warning `uses_navigation`: every navigation is refused; use `artidir.openLink` for an external link and in-page state for the rest |
| The entry calls `.folder("<name>")` with a name that `folders` does not list | not an error; warning `folder_not_declared`: every read in it will be refused; add the name to `folders` and the user will be asked (§3.3) |
| The entry names an `https:` or `wss:` host that `network` does not list | not an error; warning `network_not_declared`: the request will be blocked; add the host to `network` and the user will be asked (§4) |
| A file in `data/` is larger than `MCPReadMaxBytes` | not an error; warning `data_too_large_for_chat`: `arti_read` refuses it in MCP Apps hosts; split it into several files, or read parts with `pointer` |
| A file in an agent folder (§3.1) holds text that looks like a private key, an access token of a form that names its issuer, or a password, secret, key, or token assigned a quoted value | not an error; warning `credential_like_text`: a secret belongs in the system's keychain, through `artidir-keys` ([decision 53](../docs/decisions.md#53-keys)), or the runner's own store, never in a folder that agents and sync tools read |

`entry_not_self_contained`, `external_code`, `talks_to_model`,
`uses_web_storage`, `uses_modal_dialog`, `uses_navigation`,
`folder_not_declared`, and `network_not_declared` come from a textual scan
of the entry; the scan never parses or runs it, so a match inside a comment
is still reported.
An `external_code` URL is page text: a report shows it as it shows a name
([`cli.md` §2](cli.md#2-reports)).
`credential_like_text` comes from a textual scan of the agent folder's
files, within `ContentSearchMaxFiles` and `ContentSearchMaxFileBytes`
([`limits.md`](limits.md)); like every read of the core it never reads a
hidden name, such as `.env`, so a secret kept there goes unseen. These
issues advise authors and agents and never block anything
([decision 25](../docs/decisions.md#25-guest-client)).

## 8. Data schemas

`schemas` maps patterns (relative to `data/`) to JSON Schema (draft 2020-12)
files in the app folder, outside `data/` — an app must not be able to
rewrite its own schema.

- The first key, in manifest order, that matches a file's rel applies. A
  schema only narrows, so keys match in any spelling a filesystem may treat
  as the same, like denies ([`capabilities.md` §2](capabilities.md#2-check)).
- The host validates every write to a matched `.json` file and refuses
  violations with `schema_violation`, including the JSON Pointer of the first
  failure.
- Reads are never refused for schema reasons.
- `$ref` MAY point to other schema files inside the app folder. No remote
  `$ref` is ever fetched. A relative `$ref` resolves below the app folder
  and cannot climb out of it; a schema file reached through a link that
  leaves the app folder or enters `data/`, a `$ref` to anything else, or a
  `pattern` that needs look-around or back-references (patterns run on a
  linear-time engine) makes the schema unavailable.
- MCP clients find the schemas through `arti_inspect` and read them with
  `arti_read` before they save ([`mcp.md` §3](mcp.md#3-tools)), and
  `artidir scaffold` templates ship with starter schemas.

Schemas are optional. Without one, a `.json` file must only be valid JSON.

## 9. Not in the format

Recorded so they are not reinvented by accident:

- **Writing in a database.** A page reads one (§3.11), and a program
  fills it ([decision 34](../docs/decisions.md#34-outside-writers)).
- **Renaming files in `data/`.** A rename is a create plus a delete, with no
  atomicity between them ([decision 11](../docs/decisions.md#11-refused)).
- **Remote scripts, styles, fonts, or media** (`resourceDomains`). Network
  consent covers connections and images only (§4).
