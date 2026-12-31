# Conformance corpus

Executable cases that pin the contracts in [`spec/`](../spec/README.md). The
format is owned by [`spec/conformance.md`](../spec/conformance.md); the shape
of a case file is [`case.schema.json`](case.schema.json).

## Cases

A case's `title` says what it pins, and its `spec` names the sections that
own it. To list every case with its title:

```bash
grep -m1 '"title":' conformance/cases/*.json
```

Retired ids, never reused: A-018 to A-023, A-029, A-058, A-059, and A-145.

**Level A** calls the core. A watch case, with an id from A-100, changes the
source as another program would (`act`) and waits for notifications
(`await`), bounded in time
([`spec/conformance.md` §3](../spec/conformance.md#3-case-file)).

**Level B** runs a scripted guest from `guests/` in a real guest container,
opened as the desktop shell opens an app, while loopback listeners watch for
what it must not reach
([`spec/conformance.md` §3.1](../spec/conformance.md#31-level-b-cases)).
B-018's `resolver` listener reads, on the desktop, the unified log of
WebKit's network process for a resolver it starts for the runner, with
`log show` as the user; its names are under `.localhost`, which macOS
answers without a query leaving the Mac.

**Level C** runs the MCP host over an in-memory duplex stream with an `rmcp`
client, as a stateless 2026-07-28 client and as one that initializes
([`spec/conformance.md` §3.2](../spec/conformance.md#32-level-c-cases)).

## Fixtures

`fixtures/basic/` is a source root:

```text
notes/hello.md                    "hello\n"
notes/.hidden.md                  hidden; never listed
apps/tasks/                       app with a manifest mapping data/board.json to a schema
  app.html, arti.json, data/board.json, schemas/board.v1.json, attachments/readme.md
apps/journal/                     app without a manifest: app.html, data/entries.json
apps/notes/                       app with data/notes/first.md and a schema for data/cards/*.json
apps/readonly/                    app whose arti.json is invalid, so its data/ is read-only
apps/broken/arti.json             deliberately invalid JSON, no app.html: a folder
apps/broken/readme.md             must stay visible
inbox/readme.md                   target of an --allow-create grant; readable through it
```

`apps/broken/arti.json` and `apps/readonly/arti.json` are invalid on purpose;
`script/docs_check.py` skips JSON parsing under `fixtures/`.

`fixtures/inert/` holds one app whose manifest says 2 but keeps fields this
format gives no meaning (`type`, `data`, `live`, `protocol`, `include`), with
`log.json` outside `data/` and a note outside the app that `include` names:

```text
apps/inert/                       the app; log.json beside app.html, outside data/
notes/read.md                     what include names, which grants nothing
```

## Runners

`core/tests/conformance.rs` runs every level A case against the
dispatcher in-process, through the public API only:

```bash
cargo test -p artidir-core --test conformance -- --nocapture
```

It copies the fixture into a temporary directory for every case, so cases
never share state and never modify the repository. That directory is made
beside its place and moved there by one rename, so a watch the case starts
is shown nothing from before it
([`spec/conformance.md` §3](../spec/conformance.md#3-case-file)). It passes
each step's params as their exact text. Cases the core cannot pass yet are
listed with their reasons in `core/tests/conformance-pending.json`; they
still run, and the run fails when one of them passes, so the list only
shrinks.

`cargo test -p artidir-mcp --test conformance` runs level C, with its
pending list in `hosts/mcp/tests/conformance-pending-c.json`.

The desktop host runs level B with its tests, against the helper built
here (`cargo build -p artidir`), and keeps its pending list beside them.
Its own repository says how to run them.
