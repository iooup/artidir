# Conformance

This file owns the conformance corpus: executable cases that pin the
contracts in this directory. Every host that exposes a contract runs the
cases for it. A new behavior that is a contract gets a case before code.

## 1. Levels

| Level | Exercises | Runner | Hosts that must pass |
|---|---|---|---|
| A — core | `spec/api.md` methods under a given capability | Rust integration test (`core/tests/conformance.rs`) calling `core/rpc` in-process; the same cases over the `artidir core --stdio` channel, and over the device listener, `artidir core --listen` | core, the core helper channel, and the device listener |
| B — bridge | `spec/bridge.md` and `spec/rendering.md` §1–2.1 and §5 | The desktop host's test runner (`swift test`, XCTest's runner on macOS) hosting real guest containers (`WKWebView`) with scripted guests, including the probes of `spec/rendering.md` §2.1 (§3.1) | desktop host |
| C — MCP | `spec/mcp.md` tools and resources | Rust test with an `rmcp` client over an in-memory duplex transport | `hosts/mcp` |

## 2. Layout

```text
conformance/
├── README.md
├── case.schema.json          shape of one case file
├── cases/
│   └── A-001-read-returns-the-exact-bytes-and-their-sha256-revision.json …
├── guests/                   the scripted guests of level B cases
│   └── B-001-other-frames.html …
└── fixtures/
    ├── basic/                a source root copied to a temp dir per case
    └── inert/                an app whose manifest holds fields with no meaning
```

## 3. Case file

```jsonc
{
  "id": "A-004",
  "title": "Stale baseRevision is a conflict",
  "level": "A",
  "spec": ["spec/refs-and-storage.md#51-replace"],
  "fixture": "basic",
  "setup": [ { "write": { "rel": "notes/hello.md", "text": "changed\n" } } ],
  "principal": { "kind": "shell" },
  "steps": [
    {
      "call": "file.write",
      "params": { "ref": "main:notes/hello.md", "content": "mine\n", "baseRevision": "sha256:0000000000000000000000000000000000000000000000000000000000000000" },
      "expect": { "error": { "reason": "conflict" }, "fileUnchanged": "notes/hello.md" }
    }
  ]
}
```

- `fixture` is copied into a fresh temporary directory mounted as source
  `main` (and `other` when the case declares `"sources"`). The runner of
  levels A and C makes the sources and applies `setup` in a folder beside
  that directory, then puts the whole in its place by one rename before
  the host starts, so nothing happens at or under a source's path before
  the first step: FSEvents shows a stream what changed under its path
  shortly before it started, late and merged with the next change there
  ([`events.md` §2](events.md#2-coalescing-and-generations)).
- With `"machine": true` the core takes its sources from machine state, as
  the desktop's helper does, with `main`'s copy the default workspace
  folder. Each of `"sources"` is then a folder no source holds yet, whose
  native path a param names as `"$folder_<id>"` (`source.mount`,
  `source.setMain`); responses still never carry it. Every level A host
  starts so.
- With `"withoutMain": true` the core starts over the other `"sources"`
  alone, or over none, with machine state and no workspace folder: a core
  such as a phone's beside a Mac. It never goes with `"machine"`. A host
  that takes its sources from machine state when it is given none — the
  helper, whose `artidir core` then makes the user's default workspace
  folder `main` — does not start a case with no source, and lists it as
  pending.
- `setup` actions: `write {rel, text | bytes}`, `generate {rel, size}` (zero
  bytes of that size), `populate {folder, count}` (`count` empty files,
  `0.txt` to `<count − 1>.txt`, in `folder`, made when missing, so a case
  about a count cap stays small on disk), `symlink {at, target}` (target
  may be absolute),
  `remove {rel}`, `mkdir {rel}`, `rename {from, to}` (replacing `to`, as an
  atomic save by another program does), and, in levels A and C,
  `touch {rel, modified}`, which sets an existing file's modification time
  to `modified`, `YYYY-MM-DDTHH:MM:SSZ`.
- `principal`: `{ kind: "shell" }`, `{ kind: "guest", app: "<rel>",
  folders?: { <name>: Ref | { folder: Ref, write } },
  databases?: { <name>: Ref }, at? }` (the runner
  opens the app with `guest.open`
  as the shell, as the desktop host does, and calls as that instance; it
  first binds each of `folders` with `consent.bind`, with `write` where the
  case gives the user's answer to it, and each of
  `databases` with `consent.bindDatabase`, as the shell does
  after the user chose, so the instance holds them; with `at`, an RFC 3339
  time, `guest.open` takes it, and the instance is a guest of the past
  ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)); with `at`
  `"$name"`, a moment a `moment` act binds, the runner opens it at the
  first step made as it, once the moment is bound), `{ kind: "mcp",
  readAll?: bool, read?: [Ref], apps?: [Ref], allowWrite?: bool | [Ref],
  allowCode?: [Ref], allowCreate?: [Ref], createApps?: bool, by? }`, or
  `{ kind: "cli", put?, delete?, by? }` (`put` is the rel named to
  `artidir put`, `delete` the one named to `artidir delete`),
  or `{ kind: "device", name?, everything?, writes?: [Ref], documents?,
  sources?: [id], documentSources?: [id] }`: a device
  the user added on the Mac
  ([decision 40](../docs/decisions.md#40-devices)).
  For a device, the runner writes `devices.json` in machine state with the
  listener on and one device — its `name` (`Test device` by default),
  whether it holds everything (no by default), the
  apps it may write (`writes`, none by default), whether it may write
  documents (no by default), the mounted sources it may read (`sources`,
  none by default) and, of them, write documents in (`documentSources`,
  none by default), and the digest of a test secret — and the
  host authenticates it with that secret, as the listener does at its
  hello. A guest with `device: { name?, everything?, writes?, documents?,
  sources?, documentSources? }` is opened
  by such a device instead of the shell; the shell still binds its
  `folders` and `databases` first.
  `by` is the name the writer declares: `artidir put --by`, or the MCP
  client's `clientInfo.name`; `run`, at level A, the run it names:
  `artidir put --run` or `ARTIDIR_RUN`, or the run the MCP host minted for
  its session. The `mcp`
  fields stand for the flags of [`mcp.md` §2](mcp.md#2-grants): `readAll`
  for `--read-all`, `read` for `--read`, `apps` for `--app`, `allowWrite`
  for `--allow-write` (`true` means every source root), `allowCode` for
  `--allow-code`, `allowCreate` for `--allow-create`, and `createApps` for
  `--allow-create-apps`. With none of them the principal reads nothing. An
  app the principal creates joins its grants for the rest of the case.
  An `mcp` principal may instead have `settings`, the Agents settings,
  which the shell writes with `access.set` before the case begins (at
  level C the runner writes them as `agents.json`, §3.2), and `as`, the
  agent it is started as (`artidir mcp --as`): its grants are then that
  agent's set in them alone, or the shared set without `as`. A `cli`
  principal may have `settings` and `as` too: `as` is the agent it puts
  as (`artidir put --propose --as`), held by those settings, and its
  writes are kept as that agent's proposals.
- `expect` keys:
  - `result`: a JSON subset the result must contain;
  - `error`: `{ reason }` (and optional `data` subset);
  - `revisionOf`: the rel whose current bytes' `sha256:` must equal
    `result.revision`;
  - `fileUnchanged` / `fileEquals {rel, text}` / `fileAbsent`;
  - `entriesInclude` / `entriesExclude`: rels in `catalog.list` results.
  - `never`: strings the response must not contain anywhere.
  - `contains`: strings each of which some string in the result contains,
    at any depth, such as a fragment of the page a call returns.
- A step is one of three kinds:
  - a **call** `{ call, params, as?, bind?, expect? }`; with `"as": "shell"`
    it is made as the shell, as the desktop app would while the case's
    principal watches;
  - an **act** `{ act: <setup action> }`: another program changes the
    source between calls; or `{ act: { moment: { bind } } }`, which the
    runner's clock takes: the second now, bound as RFC 3339 under `bind`
    once that second has ended, so every record made before the act is at
    or before that moment and every one made after it is after;
  - an **await** `{ await: { notifications, as?, exactly?, withinMs?,
    quietMs? } }`: the listed notifications (`{ method, params }` subsets)
    reach the case's principal (or the shell with `"as": "shell"`) in that
    order, each within `withinMs` (10,000) of the step or the one before.
    With `exactly` (the default) nothing else arrives before them or within
    `quietMs` (500) after the last, so an empty list asserts silence. An
    exact await counts changes to paths the fixture or `setup` made:
    FSEvents may report a new file's creation and its data in separate
    windows ([`events.md` §2](events.md#2-coalescing-and-generations)), so
    a new entry is awaited with `"exactly": false`.
- The runner asks for the notifications of the case's principal and of the
  shell before the first step; a principal opened at a moment a step
  binds, from when it opens.
- `params` are passed to the dispatcher as their exact JSON text from the
  case file, so key order and number literals reach the core unchanged.
- Steps may bind values for later steps: `"bind": { "rev": "result.revision" }`
  and reference them as `"$rev"`, in params, in a step's `expect`, and in
  awaited notifications, at every level.
  A part of a bound path that is a number counts an array's elements from
  0: `result.entries.0.run`.
- A param value `{ "$repeat": [string, count] }` expands to the string repeated
  `count` times, so size-limit cases stay small on disk.
- Subset matching: every key in an expected object must match the actual
  value; an expected array matches when **each** expected element matches
  some actual element (order-free containment). Scalars compare exactly.
- File names are `<id>-<slug>.json`; the id inside the file is authoritative.

### 3.1 Level B cases

A level B case runs one scripted guest in a real guest container, opened as
the desktop shell opens an app: `guest.open` on the real core, the host
injections, the guest-host page, and the bridge host
([`bridge.md`](bridge.md), [`rendering.md` §1–2.1](rendering.md#1-guest-container)).
It has `id`, `title`, `level`, `spec`, `fixture`, and `setup` as above, and
in place of `principal` and `steps`:

- `guest`: `{ app, entry, manifest?, consent?, folders? }`. `app` is the rel
  of the app folder; `entry` names a file in `conformance/guests/`, which
  the runner writes as the app's `app.html`; `manifest` is a JSON value
  written as its `arti.json`; with `consent: true` the user has granted the
  app's network consent before it opens, and each of `folders` — a
  request's name and a Ref — is bound before it opens, as after the user
  chose that folder.
- `lacks`: `{ controls, answer }`. The host takes WebKit to lack the
  private `controls` of [`rendering.md` §2.1](rendering.md#21-channels-csp-does-not-close)
  that are named (`peerConnection`), runs its launch self-check before the
  app opens, and gets `answer`, `run` or `dont`, to the question that
  follows. Without it the check is taken to have passed.
- `listen`: loopback listeners the runner starts first — `http` (it records
  each request line and answers `200`; requests, WebSocket, EventSource, and
  navigations reach it), `preconnect` (one only a preconnect would reach),
  `stun`, `stunBlank`, and `stunSrcdoc` (UDP, where ICE traffic would land),
  and `resolver`, which watches for a name the host's web engine resolves
  for the runner — what a DNS prefetch does — and ends, once the guest is
  done, with a control: a hint of a name of its own, outside any guest
  container, which must be seen to resolve. Probe names are under
  `.localhost`, which the system resolver answers itself, so nothing
  leaves the machine. In the entry, `{{name}}` becomes
  that listener's port, `{{app}}` the app's Ref, and `{{nonce}}` a fresh
  label for the host names a probe uses.
- `user`: what the user does, in order:
  `{ after, click: [x, y], pick?, save? }`.
  Once the guest has reported the result `after`, the open panel is set to
  return the files `pick` lists (`{ name, text }`, written to a scratch
  folder), the save panel to keep what it offers in that folder where
  `save` is `true` and to be cancelled otherwise, and the user clicks at
  `click`, in points from the guest's top left.
- `acts`: what another program does to the source, in order:
  `{ after, act }`. Once the guest has reported the result `after`, the
  runner applies `act`, a setup action, in the source root.
- The guest reports as any guest speaks to its host: notifications
  `b/result { name, outcome }` and `b/done`, which the bridge host ignores
  and the runner reads from what reached it. The case ends at `b/done`, and
  fails 30 seconds after the guest opens without it.
- `expect`:
  - `runs`: with `false`, no guest runs, and of what follows only `asked` is
    read; `true` when absent;
  - `asked`: how many times the self-check's question was shown;
  - `results`: each named outcome, exactly (`{{app}}` is replaced here too);
  - `bridgeNever`: strings no message that reached the bridge host contains;
  - `silent`: listeners that saw nothing — for `resolver`, no name resolved
    before its control; a `resolver` whose control was not seen fails the
    case, since it could not tell;
  - `panels`: how many times the open panel was shown;
  - `saves`: each save panel shown, in order: `{ name, text? }`, the name it
    offered and the text of the file kept, absent when the user cancelled;
    each file kept is marked as one from elsewhere;
  - `controlsOff`: WebKit preferences the guest's container reports off
    (`peerConnection`, `dnsPrefetching`);
  - `fileUnchanged`, `fileEquals`, and `fileAbsent`, as above.
- The runner fails a case whose guest reported anything containing the
  native path of its source root or of the scratch folder of picked files.

### 3.2 Level C cases

A level C case runs the MCP host (`hosts/mcp`) over an in-memory duplex
stream with an `rmcp` client, twice: as a stateless client of protocol
2026-07-28 and as a client that initializes. It has the fields of §3, with
these differences:

- `principal` is `{ kind: "mcp", … }` with the grant fields of §3 and
  `modelWrites` (`--model-writes`), or with `settings`: a JSON value the
  runner writes as `agents.json` in machine state, from which the server
  takes its grants instead of flags ([`mcp.md` §2](mcp.md#2-grants)),
  and `as`, the agent the server is started as.
  With `device: { name?, everything?, writes?, documents?, sources?,
  documentSources? }` a device stands beside the agent: the runner writes
  it in `devices.json` as §3 has it for a device principal and
  authenticates it with the test secret, as the listener does, so the
  user's phone can act on what the agent did.
- A step is one of:
  - a **tool** step `{ tool, arguments, bind?, expect? }`: `tools/call`.
    `expect` holds `result` (a subset of `structuredContent`), `error`
    (`{ reason, data? }`: the result is an error whose `structuredContent`
    has that reason and contains `data`), `text` (how the text mirror
    begins), `textAtMost` (a limit of [`limits.md`](limits.md), by name:
    the text mirror holds at most that many bytes), `contentBytes` (the
    bytes of `structuredContent.content`, a string), `never` (strings the
    result must not contain), `contains` (as in §3), and `fileUnchanged` /
    `fileEquals` /
    `fileAbsent`. Without `error` the result must not be an error. `bind`
    paths start at the result, such as `structuredContent.revision`;
  - a **list** step `{ list: "tools" | "resources", expect }`: `include`
    (subsets, each matching some listed item), `exclude` (tool names or
    resource URIs not listed), and `never`;
  - a **read** step `{ read: <uri>, expect }`: `resources/read`, with
    `result` (a subset of the result), `error: true` for a refused read,
    `never`, and `contains`;
  - an **act** step, as in §3;
  - a **call** as the shell, `{ call, params, "as": "shell", bind?,
    expect? }`, for what the user does in the desktop app meanwhile
    (network consent, say) or sees there (history, say); it must not be an
    error, its result contains `expect.result` and none of `expect.never`
    when given, and `bind` paths start at its result, such as
    `entries.0.run`;
  - a **call** as the device, `{ call, params, "as": "device", bind?,
    expect? }`, made as the principal's `device`: `expect` is a level A
    call's (§3), an `error` among it, and `bind` paths start at its
    result. A level A step is never made as a device.
- The client declares the principal's `by` as its `clientInfo.name`, and
  `rmcp` otherwise.
- The runner fails a case when anything the server sent carries a
  temporary root's native path.

## 4. Rules

- Cases are data. The runner is the only code; it must not special-case ids.
  One runner (the `conformance/runner` crate) serves every host for level
  A, and level C's runner shares its case files, setup actions, matching,
  and pending lists; a host skips the cases whose principal it does not serve — the core
  helper channel serves the shell and the guests it opens, the device
  listener a device and the guests a device opens, and the CLI and MCP
  principals are minted in-process — and reports them as not served. Level B has one
  runner, the desktop host's, kept with its tests.
- A host that cannot pass a case yet lists it, with the reason, in its own
  pending list (for the core, `core/tests/conformance-pending.json`; for the
  desktop host's level B, one beside its tests). A
  pending case still runs; the run fails when a pending case passes or when
  the list names no case, so the list cannot go stale.
- The runner fails any case whose responses or notifications contain the
  absolute path of a temporary source root: payloads carry Refs, never native
  paths.
- A case names the spec anchors it pins; `script/docs_check.py` verifies those
  anchors exist.
- Case ids are stable. A retired case is deleted, not renumbered.
- Fixtures contain only content written for artidir.
