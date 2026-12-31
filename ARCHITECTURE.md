# artidir architecture

Status: [`ROADMAP.md`](ROADMAP.md) owns what is built and what is open. This document owns the system shape:
invariants, containers, layering, key flows, and the reasons behind them.
Exact formats and wire shapes live in [`spec/`](spec/README.md); rationale
for individual decisions lives in [`docs/decisions.md`](docs/decisions.md).

## 1. Purpose and invariants

artidir discovers, renders, and safely persists ordinary files in folders the
user selects. It makes the same files and apps reachable from a desktop
shell, a command line, and AI agents without giving any of them more
authority than the user granted.

> **Disk is the truth; every host is a lens.**

| # | Invariant | Consequence |
|---|---|---|
| I1 | **Ordinary files are authoritative.** | No content database. Catalogs, search indexes, and caches are disposable projections rebuilt from disk. |
| I2 | **Mounting is consent.** | The workspace source `main` exists without consent. Every other source needs an explicit user mount in the desktop host. Mounting consents to the contract of each app inside the folder: it reads its own folder and writes only its `data/` there ([`format.md` §2](spec/format.md#2-what-an-app-may-do)). A path, URL, label, or manifest text grants nothing beyond that. What a manifest asks for past it, the user grants app by app: network, for an exact host list ([decision 18](docs/decisions.md#18-apps)); a folder, by choosing it for a name, to read, and to write only where the app asked to and the user agreed to that as well ([decision 38](docs/decisions.md#38-app-folders)); another program's database, by choosing the file, to query and never write ([decision 61](docs/decisions.md#61-databases-an-app-reads)); a key, by binding it to a name at one host, which the app then uses and never sees ([decision 53](docs/decisions.md#53-keys)); and the list of what waits across apps, which its page reads through the bridge alone, in the desktop host ([decision 47](docs/decisions.md#47-what-waits)). |
| I3 | **Presentation grants no authority.** | Artifact HTML runs sandboxed in its own web content process, never at a trusted origin, never with host bindings. |
| I4 | **Authority is an explicit capability.** | Every core call is checked against a capability by one pure policy function, and it alone grants. A write it allows may still be refused by a rule of the app's own manifest, as the app's schema and shapes refuse one; the rule by which an app says only a window answers it is such a refusal ([`format.md` §3.5](spec/format.md#35-the-outbox-its-receipts-and-what-waits)). Transports authenticate principals; they never decide policy. |
| I5 | **Writes are narrow and honest.** | Replace is digest-guarded, atomic, bounded, and serialized per path. Create is no-clobber. There is no multi-file transaction. |
| I6 | **Events are invalidations.** | A change notification says "re-read"; it never carries authoritative content. Durable reads reconcile truth. |
| I7 | **Zero configuration stays useful.** | A folder without a manifest is browsable; a folder with `app.html` is an app without one ([decision 18](docs/decisions.md#18-apps)). An invalid manifest is ignored, never hides files, and leaves an app read-only. |
| I8 | **Portable behavior is versioned and fails closed.** | Manifest `arti`, bridge protocol, API version, and CLI report version are explicit; unknown major versions are refused, unknown fields preserved. |
| I9 | **One lifecycle owner per process.** | The desktop host runs only as the app the user opened: no login item and no launch agent. Closing the last main window quits after the dirty-state guard, unless a device may reach this Mac: then the app stays open with no window until the user quits it ([decision 40](docs/decisions.md#40-devices)). |
| I10 | **The core stays small.** | No account, sync protocol, job runner, scheduler, embedded agent, network producer, or content plugin. See [decision 11](docs/decisions.md#11-refused). |

### The design in one table

| Area | artidir | Decision |
|---|---|---|
| Shape | Spec, then a Rust core, then thin hosts (desktop, CLI, MCP) | [decision 2](docs/decisions.md#2-layers), [decision 22](docs/decisions.md#22-rust) |
| Revisions | `sha256:` of the content; safe to show and to send over any transport | [decision 3](docs/decisions.md#3-revisions) |
| Authority | Explicit capabilities `{principal, grants, ops}` that one policy function evaluates | [decision 4](docs/decisions.md#4-one-policy-check) |
| Protocols | JSON-RPC 2.0 everywhere; the guest bridge speaks the MCP Apps dialect | [decision 5](docs/decisions.md#5-protocols) |
| App authoring | One self-contained HTML file that uses the client every host injects — hand-written, from a template, or from the author's own bundler — checked by `artidir check`; nothing beside the entry loads, and a per-app origin waits for evidence | [decision 6](docs/decisions.md#6-guest-pages), [decision 22](docs/decisions.md#22-rust), [decision 25](docs/decisions.md#25-guest-client), [decision 29](docs/decisions.md#29-app-origin) |
| Apps | A folder with `app.html` that writes only its `data/` there; the manifest is optional and grants nothing | [decision 18](docs/decisions.md#18-apps) |
| Data contracts | Optional JSON Schema per pattern in `data/` | [decision 7](docs/decisions.md#7-data-schemas) |
| Preferences | A file in the workspace; mounts stay machine-local | [decision 8](docs/decisions.md#8-preferences) |
| Agents | CLI plus an MCP server that shows agents only what the user allows and renders apps inside MCP Apps clients such as Claude, VS Code, and Cursor. ChatGPT reaches a server only at a public HTTPS address or through OpenAI's own tunnel, so it needs a remote setup | [decision 12](docs/decisions.md#12-the-mcp-host), [decision 23](docs/decisions.md#23-what-agents-see) |
| Agents that fill apps | An agent describes itself in a card, a folder's `arti.json`; a window shows each card's state and runs, and schedules and installs no agent | [decision 33](docs/decisions.md#33-agents-and-their-cards) |
| Desktop | A native macOS shell, in a repository of its own; the core runs as a helper process; one web view per guest | [decision 14](docs/decisions.md#14-the-mac-shell) |

## 2. System context

```text
                 ┌───────────────────────────── the user's Mac ─────────────────────────────┐
                 │                                                                           │
  user ────────► │ artidir desktop ─┐                                                          │
                 │                 │                                                          │
  coding agent ─►│ artidir CLI ─────┼─► artidir core ──► mounted folders (ordinary files) ◄──┐  │
  (Claude Code,  │                 │                                                      │  │
   Codex, …)     │ artidir mcp ─────┘                                                      │  │
                 │     ▲  stdio / loopback HTTP                                           │  │
                 └─────┼──────────────────────────────────────────────────────────────────┼──┘
                       │                                                                  │
  chat agent ──────────┘ (Claude, ChatGPT, VS Code, Cursor — as MCP clients)              │
  external producers (scripts, launchd jobs, cloud agents via git) ── write versioned files ┘
  sync tools (git, iCloud Drive, Syncthing) ── replicate folders; artidir never syncs
```

The user's phone reaches the same core while the desktop app runs:
`artidir core --listen`, which the app starts in a process of its own,
listens on loopback, and a carrier the user runs — a tailnet's TCP
forwarder — brings a port of their private network to it. The phone
speaks as a `device` the user added on the Mac, with what the user let it
do there and nothing else, and to no listener but the one that proves the
key its pairing link named; artidir runs no carrier and makes no request
([decision 40](docs/decisions.md#40-devices)).
On a machine with no desktop app — a server with a lasting disk — `artidir
serve` runs the same listener, kept running by the user's own service
manager, and follows `devices.json` itself
([decision 54](docs/decisions.md#54-cores-elsewhere)).

External producers and sync tools are outside artidir. They integrate through
files only, in one of two ways. Through a door — the bridge, MCP, or the
CLI's `put` — a write gets the policy check, the data checks, the
base-revision guard, and history. Straight to disk, a write gets none of
them, but it is still valid, because disk is the truth. Either way, the
write invalidates whoever watches the file. Integrations that artidir owns
use a door wherever one reaches
([decision 34](docs/decisions.md#34-outside-writers)).

A producer that needs a database keeps it as its own **ledger**. The app
reads it where it is, in the app's own `data/` or wherever the user chose
([decision 61](docs/decisions.md#61-databases-an-app-reads)), or the
producer writes into the app **projections** of it, files computed for the
app's views. artidir writes nothing in a ledger and keeps no copy of one;
I1 holds for what artidir stores, not for what a producer keeps
([decision 34](docs/decisions.md#34-outside-writers)).

A tool that carries a remote into a mounted folder or out of it, and wants
what a door gives, keeps five rules:

- It brings data in with `artidir put`: `--create` for a new file, else
  `--base` and the revision it last wrote or read. Where the user changed the file since, the remote's
  version is kept apart, never written over it. A remote delete is never
  applied by itself.
- A remote that carries someone else's writes fills one subtree the user
  named; nothing that arrives, an agent's card included, widens it.
  Outside an app's `data/`, files come only from the user's own replica,
  but for an agent's run records.
- It keeps its repository in its own state, outside every mounted folder,
  and declines a folder already inside a Git working tree the user manages.
- A remote's credentials stay with git's credential helper, the system's
  keychain, or the host's own command. No door reads, stores, or passes
  them.
- The user chooses what it sends off the Mac, source by source, and where
  it is kept when the host offers a choice.

## 3. Containers

```text
spec/            formats · API schema · bridge dialect · limits · conformance corpus
   │ generates, through xtask (Rust types in core/, the Swift client in clients/swift/)
   ▼
base/            Rust library crate artidir-base: the code the core and its companions share, which grants nothing (decision 56)
   │ linked by fs/, core/, run/, keys/, and query/ alone
   ▼
fs/              Rust library crate artidir-fs: secure roots, every name below a folder opened with no link followed that leaves it; unsafe only in its sys (decision 56)
   │ linked by core/ and run/ alone, never keys/
   ▼
core/            Rust library crate artidir-core, host-agnostic, synchronous
   │
   ├── hosts/channel   artidir-channel crate: the helper channel's service for one host principal and its guests, apart from its binding
   ├── the Mac app     a window, in a repository of its own (decision 42): native macOS, in Swift; runs the core as a helper; renders guests; the only host with windows
   ├── hosts/cli       artidir binary: version, contract, check, scaffold, adopt, get, put, delete, take, settle, logs, open, doctor, usage, serve, device, core --stdio, core --listen, mcp
   └── hosts/mcp       artidir-mcp crate: tools + MCP Apps ui:// resources over stdio or loopback HTTP (rmcp)
kit/             @artidir/client, which every host injects into every guest; the storage layer, injected into an entry that uses web storage; the download layer, into one that names `download`; the database layer, into one that names `database`; optional house style
clients/swift/   the API's Swift client; a window written in Swift compiles a copy it checks against this one
run/             artidir-run binary: the companion that starts the agents the user enabled, shipped with the Mac app and in the Linux release; links nothing above but base/ and fs/, and nothing above links or starts it (decision 51, decision 56)
keys/            artidir-keys binary: keeps the keys the user named in the system's keychain and sends the request each is bound to through the system's curl; links nothing above but base/ and no network code, and nothing above links it, or starts it but the Mac app (decision 53, decision 56)
query/           artidir-query binary: runs one read-only statement on one SQLite database for an app, and ends; links nothing above but base/, and nothing above but hosts/cli starts it (decision 61, decision 56)
xtask/           code generation and repository checks (development only)
```

| Container | Owns | Does not own |
|---|---|---|
| `spec/` | Every externally observable shape and limit | Implementation choices |
| `base/` | What decides no authority and the core and the companions share: the caps of `spec/limits.md`, Refs, exact JSON text, times and durations, the characters that move or hide text, an agent's card ([decision 56](docs/decisions.md#56-shared-crates)) | Policy, principals, writes in a source, RPC, machine state; any file, program, network, or environment |
| `fs/` | Opening a folder by its descriptor and every name below it with no link followed that leaves it: a source's roots, the resolved Ref of what is open, listing, the one walk of a tree, reading, and the writes the core's store and history make through them (create no-clobber, rename no-replace, staging, flush); a folder outside every source, for the companion; a host's secret file; the one module that may allow unsafe code ([decision 56](docs/decisions.md#56-shared-crates)) | Policy, principals, what may be written where, RPC, machine state; the watcher of a root, which stays the core's |
| `core/` | Refs, secure file access, revisions, manifests, catalog, search, watch, policy, RPC dispatch, guest contracts | Windows, UI, transports, native dialogs, network |
| `hosts/channel` | The helper channel's envelopes, who may speak on a channel, its workers and their priorities, and forwarding each principal's notifications | Any binding (pipes, sockets, a C ABI), any authentication of the host principal, any policy |
| The Mac app, a window | Windows, menus, native picker, the native shell, guest containers, the bridge host, the dirty-state guard, the core helper's lifecycle | Any policy decision; any direct file access |
| `hosts/cli` | Offline authoring and reports; the `core --stdio` helper transport and its second binding, the device listener (`core --listen`); `serve`, which runs that listener where no desktop app does and follows `devices.json`; `device`, the shell of a helper of its own that calls only `devices.*` | Mounting, runtime revisions, connecting to a running desktop host, any carrier beyond loopback |
| `hosts/mcp` | MCP transports, tool and resource mapping, MCP Apps resources, token checks | Policy beyond mapping a client to a principal |
| `kit/` | The guest-side protocol client, the storage layer that keeps a page's web storage as files through it, the download layer that hands a file a page made to its host, the database layer that gives a page a handle on a database its manifest names, and optional styles | Anything a guest could use to gain authority |
| `clients/swift/` | The API's types and method table in Swift, generated from the schema, and the JSON value they use | Any transport or window code; the copies a window compiles, which that window writes and checks |
| `run/` | The list of the agents the user enabled on this machine, each one's digest and outboxes, starting each only as it was enabled or, where the user chose `--follow`, as its folder is then, and its own service ([decision 51](docs/decisions.md#51-the-companion)) | Anything of the core but `base/` and `fs/`, its machine state, a principal of its own, any write in an app, any socket |
| `keys/` | The bindings of the keys the user named (a name, one host, the header a key is sent in, the headers a caller may set), asking the system's keychain for a key at the moment of a request, one request to the bound host through the system's `curl`, and its log of uses ([decision 53](docs/decisions.md#53-keys)) | A key anywhere but the keychain (or, with none, its own keys file), network or TLS code of its own, the path of a program or its folder from a caller, any write in a workspace, a daemon or a socket, anything of the core but `base/`, its machine state |
| `query/` | One read-only statement on one SQLite database, in a short process of its own: opening only the file the core saw, denying what does more than read, and its bounds ([decision 61](docs/decisions.md#61-databases-an-app-reads)) | Which app may ask, and of which database, which the core decides; any write; anything of the core but `base/` |

## 4. Core modules and dependency rules

`core/` is the `artidir-core` crate ([decision 22](docs/decisions.md#22-rust)).
`core/fsroot` names its `fsroot` module (`core/src/fsroot.rs`). What the
core shares with the companions is two crates
([decision 56](docs/decisions.md#56-shared-crates)):
`artidir-base`, in `base/`, whose modules the core uses under their own
names, so `base/ref` is its `refs` module (`base/src/refs.rs`), because
`ref` is a Rust keyword; and `artidir-fs`, in `fs/`, which the core
reaches as `core/fsroot`, beside the watcher of a root, its own.

```text
base/limits     Every cap from spec/limits.md as named constants; the core exports them as its own limits
base/ref        Source IDs, Refs, portable relative paths (parse, canonicalize, compare)
base/jsontext   Exact JSON text: re-indent changing only whitespace; the text a JSON Pointer names; a member changed, added, or removed with every other byte kept
base/time       RFC 3339 in UTC, read with any offset; calendar days; a run record's stamp
base/duration   A duration as a card's expect is written, and the same in words
base/text       The characters that move or hide text, and the escape, the single line, and the clip that keep them out of what a person reads
base/card       An agent's card: its types, its bounds, and each problem it finds, with where; the manifest and artidir-run read a card by it
base/base64     Bytes as base64 and back, one spelling each
base/grammar    The id an outbox file, a run, and a key share; a host as a manifest's network writes one
```

```text
core/fsroot     artidir-fs's secure roots over cap-std Dir: symlink-safe open, stat, list, a bounded walk of a tree, rename-no-replace, and where a root lies; and each root's watcher, the core's
core/store      Bounded read, digest revisions, replace, create, delete, directory locks
core/manifest   optional arti.json v2, an agent's card among it, by base/card: parse, validate, normalize, ignore when invalid
core/scope      Bounded glob grammar compiled to linear-time matchers; folding
core/schema     Optional JSON Schema validation for files in an app's data/
core/shape      The format's shapes for an outbox file, the receipts file, and the waiting file: a write must have its shape
core/tile       The line and the count an app's tile shows, and the values its icon is drawn with
core/drawing    The drawing an app's manifest holds for its icon: its paths as lines and curves, its parts as the values light them
core/catalog    Listing and scanning with caps; artifact classification
core/search     In-memory index over names, manifest text, tags; bounded on-demand content scan; folding
core/watch      Exact-path and directory watches (one FSEvents stream per source on macOS), coalescing, generations, health
core/policy     Principals, capabilities, grants, check()
core/guest      App contracts (read the folder, write data/, consented hosts); bridge tools
core/prefs      Workspace preference file and machine-local state (sources, consent, agents, shell state)
core/history    Machine-local undo: previous bytes by digest, rendered entries, activity log, restore
core/held       Has history hold the version each app's own files have now, as the watch tells of changes
core/diag       Bounded per-app diagnostics reported by guests and MCP Apps views
core/proposals  What named agents propose where they may not write, bounded per agent, until the user accepts or rejects it
core/waiting    What an app's agents wait for from the user: a waiting file's items, an answer's id and its file, and the statuses the receipts hold
core/seed       The workspace's seed: examples/ embedded, published no-clobber into main, recorded in seeds.json
core/templates  The embedded templates/ that artidir scaffold and app.create start from, and the page artidir adopt makes an app, published by a no-replace rename
core/rpc        JSON-RPC 2.0 dispatcher, generated API types, error mapping; each agent card's state (catalog.agents)
core/report     Versioned, path-free CLI and check reports, the machine's (doctor) and its use (usage) among them; every host's refusal hints; base/text's characters that move or hide text, for the hosts
core/ctx        Ctx: the deadline and cancellation every I/O function takes first
core/clock      The injected clock, and a fake one for tests
```

Rules:

- `artidir-base` decides no authority: no policy, principal, write in a
  source, RPC, or machine state. It links nothing of the workspace, and
  only the core, `artidir-fs`, `artidir-run`, `artidir-keys`, and
  `artidir-query` link it;
  its sources name no file, program, network, or environment. `cargo
  xtask check` holds these.
- `artidir-fs` decides no authority either: it opens, lists, walks, and
  reads with no link followed that leaves a folder, says where a root
  lies (the folders above it, its volume) for the core to judge, and
  writes only what its caller asks. Of the workspace it links `artidir-base` alone, and
  only the core and `artidir-run` link it, never `artidir-keys`, so its
  calls and its unsafe module stay out of that program's build. `cargo
  xtask check` holds these. `artidir-fs` reaches the filesystem alone:
  outside its tests it starts no program, opens no socket, and reads no
  environment.
- `base/`, `core/scope`, and `core/policy` are pure: no filesystem, no clock
  except through an injected trait.
- In the core, only `core/fsroot` touches the filesystem. Inside a source, only
  `core/store` writes — a file's bytes, a folder, or a staged tree
  published whole — so its caps, digest guards, and locks hold for every
  writer. `core/catalog` reads manifests, and `core/history`,
  `core/diag`, and `core/proposals` keep the machine's own state outside
  every source. Every
  other module calls `core/fsroot` only to open roots, stat, list, walk,
  and watch; the one other write makes the default workspace folder
  before it is a source. `cargo xtask check` fails on a byte read or
  write anywhere else. Every walk of a tree goes through `core/fsroot`'s
  one walk, which checks each folder where it resolves, gives it still
  open so its files are read in it, and stops at
  `ScanMaxDepth` and `ScanMaxEntries`, except two that `core/fsroot`
  keeps apart because they open each folder by name from the one above:
  the count of an app's data files and `doctor`'s search for temporary
  files ([decision 15](docs/decisions.md#15-file-identity)).
- `core/rpc` is the only entry point hosts use. The crate exports `rpc`, the
  generated API types, `limits`, and `report`; every other module is private,
  so the compiler enforces the boundary. The one exception is `fuzz`, the
  entry points of the fuzz targets in `core/fuzz/`, compiled only under
  `cfg(fuzzing)` by `cargo fuzz`. An `xtask` check enforces the exports and
  the dependency allowlist.
- Beside the dispatcher and the generated API types, `rpc` re-exports only
  what a host needs to call them: the dispatcher's configuration
  (`Config`, `SourceConfig`, `ConfigError`), its `Response` and
  `Notification`; who calls and what a transport mints (`Ctx`,
  `Principal`, `PrincipalKind`, `CliGrants`, `McpGrants`, `MintError`,
  `AgentSettings`); the codecs a host carries content and times with
  (`base64`, `from_base64`, `parse_rfc3339`, `parse_duration_minutes`)
  and writes a Ref into a URI with (`percent_encode`);
  and the helpers that act on a native path a host names, not through a
  source. `scaffold`, `scaffold_check`, and `scaffold_files`, with `Style`
  and `ScaffoldError`, make a new app's folder for `artidir scaffold`,
  published by a no-replace rename, and `adopt_files` the files of one
  made from a lone page for `artidir adopt`. `read_secret` and `write_secret`, with
  `SecretError`, keep the MCP host's bearer token in a file of its
  owner's alone (`artidir-fs`'s `secret`); they take no `Ctx`, since each
  reads or writes one small file once, as the host starts.
  `DeviceSettings` and `DeviceRecord` are machine state's `devices.json`
  as the device listener reads it, authenticates a hello against it, and
  hands the record to `mint_device`; `secret_digest` is the one form a
  device's secret takes in that file. `cargo xtask check` holds `rpc`'s
  re-exports to this list.
- Unsafe code is denied workspace-wide. Only the audited `sys` module of
  `artidir-fs` (`fs/src/sys.rs`) may allow it, and `cargo xtask check` fails on `allow(unsafe_code)`
  anywhere else (Rust's `forbid` cannot carry an exception).
- The core is synchronous and has no async runtime. Every function that does
  I/O takes a `Ctx` (deadline and cancellation) first and honors it.
- No panic crosses the dispatcher: each request runs under `catch_unwind`,
  and a panic becomes `internal` with a correlation id.

## 5. Key flows

### 5.1 Open an app in the desktop host

```text
Shell (Swift)                          core helper: artidir core --stdio
    │ {as: shell} guest.open{ref} ───────►│ inspect manifest, derive guest
    │                                     │ contract + capability G
    │◄──── {instance, entry html + CSP, contract}
    │ create guest container: one WKWebView, own process, non-persistent store
    │ load artidir-host://guest/ (trusted guest-host page, CSP header)
    │ guest-host page mounts <iframe sandbox="allow-scripts" srcdoc>: CSP + tokens + client
    │ guest → ui/initialize ─► guest-host page ─► bridge host ─► hostContext
    │ guest → ui/notifications/initialized
    │ bridge host → tool-input, tool-result {InitialState}
    │ guest → tools/call … ─► bridge host ─► {as: instance} request ─► core under G
```

### 5.2 Guest save

```text
guest: tools/call arti_save {app, file, data, baseRevision}
guest-host page: exact event.source → relay to the bridge host
bridge host: main frame of this instance's web view; app is the instance's own
             → {as: instance} tool.call → capability G
core: policy.Check(G, write, ref) → JSON valid → schema valid (if declared)
      → lock(parent dir) → digest(current) == baseRevision
          ? write the JSON text re-indented to temp, fsync, tell the watch,
            rename, fsync dir, settle the watch's record
          : conflict{current revision}
bridge host → result {revision}      (only now is the save acknowledged)
watch: a window that sees the rename before the record is settled waits
       for it; then the self-write echo is suppressed by digest, and other
       subscribers get an invalidation (self)
```

### 5.3 External change

```text
editor/producer writes data.json
core/watch: event → coalesce (50 ms) → generation++ → invalidated{refs}
bridge host: for each guest whose contract watches the file:
     clean guest  → notifications/artidir/changed {file, revision} → guest re-reads
     dirty guest  → keep candidate; show "changed on disk" bar; never overwrite unsaved input
shell: re-list open folders from a fresh snapshot
```

### 5.4 An agent reads through MCP

```text
MCP client ─ tools/call arti_read {ref} ─► hosts/mcp
hosts/mcp: transport auth (stdio = local user; HTTP = bearer token) → principal mcp
           → capability from the Agents settings or flags (default: nothing readable) → core/rpc tool.call
← structuredContent {ref, revision, content}; text content mirrors it for non-structured clients
```

### 5.5 An artidir app inside Claude (MCP Apps)

```text
Claude ─ tools/call app_main_tasks ─► hosts/mcp (a visible app) ─► InitialState (no content)
Claude ─ resources/read ui://artidir/main/apps/tasks/app.html ─► core app.entry: the entry + client
Claude renders it in its sandboxed iframe, with no network; the injected client speaks the same dialect
app ─ tools/call arti_read / arti_save {app, file, …} ─► Claude proxies ─► hosts/mcp
    ─► tool.call under the mcp capability ─► same tool code and store path as 5.2
```

### 5.6 An app built in a chat

```text
user in Claude: "build me a habit tracker"
Claude ─ tools/call arti_contract ─► the rules, the client API, the templates
Claude ─ tools/call arti_create_app {name, template | html, files} ─► hosts/mcp
hosts/mcp: createApps granted? ─► core app.create: stage apps/habits-tracker/, no-replace rename
         ─► { ref, issues }; the new app joins the grants and agents.json ─► tools/list_changed
desktop: the main:apps subscription fires ─► catalog.apps ─► the new app is in the rail; its data/ is ordinary files
Claude ─ tools/call app_main_habits_tracker ─► renders it in the chat; saves go to data/
view: an uncaught error ─► injected reporter ─► tools/call arti_log ─► the app's diagnostics
user: "add a streak counter"
Claude ─ arti_diagnostics, arti_read app.html ─► arti_update_app {app, text, baseRevision}
       ─► digest-guarded replace; history keeps the previous entry ─► { revision, issues }
```

The same `app.html` runs in the desktop host and in any MCP Apps host, and
the same core code runs its tools. The authority differs: in the desktop
host a call runs under the instance's capability G; an MCP Apps host does not
say which view made a call, so there it runs under the `mcp` capability that
the Agents settings bound — nothing readable by default — and the app gets no
network ([`spec/mcp.md` §6](spec/mcp.md#6-security)).

### 5.7 An agent fills an app

```text
agent folder main:agents/importer/arti.json: { agent: { fills: [main:apps/budget/data/inbox], expect: P31D, … } }
script, scheduled job, or coding agent ─ artidir put --base | --create ─► main:apps/budget/data/inbox/…
       (or a chat agent through arti_save; or straight to disk)
core/watch: invalidation of the filled folder ─► shell: the Agents section re-reads catalog.agents
            (also on a change in main:agents, and each minute while artidir runs)
core: each card the shell may read → per fill: newest file, its time, its data state, its writer (history)
      → its state, one of those spec/api.md §3 names
shell: the app's own toolbar, a dot on its tile, the sidebar's Agents card, the section and its inspector
user: Copy Prompt ─► a prompt the shell writes from Refs, times, and the state, no card text ─► the user's own agent
```

A card is a claim shown to the user: it grants nothing, and its text never
reaches a prompt. artidir runs, schedules, and installs no agent; the agent
keeps its own schedule and its card
([decision 33](docs/decisions.md#33-agents-and-their-cards),
[`spec/format.md` §3.1](spec/format.md#31-agent-cards),
[`spec/api.md` §3](spec/api.md#3-methods)).

## 6. Authority model

Five principal kinds exist: `shell`, `guest`, `cli`, `mcp`, and `device`. A
capability is a list of grants — source, subtree or exact files, include/exclude
patterns, and an operation set. `policy.Check(cap,
op, ref)` is the only authorization function: it alone grants. A write it
allows may still be refused by a rule of the app's own manifest, as the
app's schema and shapes refuse one. The rule by which an app says only a
window answers it is such a refusal: it reads the manifest at the time of
the write and the caller's principal kind, and refuses `mcp` and `cli`
an answer's file there ([decision 47](docs/decisions.md#47-what-waits)).
A guest's capability is derived
from its app and never leaves the host. The full model, minting rules, and
the table of which principal may do what are in
[`spec/capabilities.md`](spec/capabilities.md).

## 7. Content, preferences, and machine state

| Kind | Where | Travels with a copied folder | Owner |
|---|---|---|---|
| Content | Mounted folders | Yes | The user and their tools |
| Preferences (theme, accent, density, Markdown's size, Home's ground) | `.artidir/preferences.json` in the workspace; with no workspace folder, `preferences.json` in machine state | Yes, with the workspace; no, in machine state | [decision 8](docs/decisions.md#8-preferences), [`spec/refs-and-storage.md` §6](spec/refs-and-storage.md#6-preferences-and-machine-state) |
| Machine state (mounts with absolute paths, pins, recents, when each app was seen, the days of use, the rail's layout, network consent, the folders, databases, and keys bound to apps, agent settings, the devices and the key the listener proves this machine with, the seeds handled, history, diagnostics, proposals) | Platform config dir (`~/Library/Application Support/artidir/`) | No | Same spec section |

Machine state never becomes content authority. The workspace is seeded
additively from `examples/` when its folder is chosen and each time the
desktop's core helper starts: no-clobber, idempotent, marker-last, and never
touching an extra mount.

## 8. Rendering

Each guest renders in its own guest container: a `WKWebView` with its own web
content process and a non-persistent data store, holding a trusted guest-host
page and, inside it, a sandboxed `srcdoc` iframe (`sandbox="allow-scripts"`,
no `allow-same-origin`) with a host-injected CSP that allows no network
but the hosts the user consented to for that app. The container refuses every
navigation but the load of the guest-host page and of frames without a URL
inside it, and closes the channels CSP does not cover (WebRTC, preconnect and
prefetch hints, DNS prefetch). Every host
injects the guest client, `window.artidir`, so no app carries a copy of it
([decision 25](docs/decisions.md#25-guest-client)). An app's
entry carries all it needs, and nothing beside it loads
([decision 29](docs/decisions.md#29-app-origin)).
Thumbnails and previews run no script. Markdown is sanitized and cannot fetch
passively. See [`spec/rendering.md`](spec/rendering.md) and
[decision 14](docs/decisions.md#14-the-mac-shell).

## 9. Hosts

| Host | Transport to core | Principal(s) | Spec |
|---|---|---|---|
| Desktop | Child process: the app spawns `artidir core --stdio` and exchanges JSON-RPC envelopes over its pipes | `shell` for the app; `guest` per guest instance | [`spec/api.md`](spec/api.md), [`spec/bridge.md`](spec/bridge.md) |
| CLI | In-process call into the core crate through `core/rpc` | `cli` | [`spec/cli.md`](spec/cli.md) |
| `artidir device` | Child process: it spawns `artidir core --stdio` and owns its input, as the desktop does | `shell`, calling only `devices.*` | [`spec/cli.md`](spec/cli.md), [decision 54](docs/decisions.md#54-cores-elsewhere) |
| MCP | In-process call, as the CLI's; its clients reach it over stdio or loopback Streamable HTTP (stateless, MCP 2026-07-28) | `mcp` | [`spec/mcp.md`](spec/mcp.md) |
| Device listener | TCP on loopback, started by the desktop app while the user has it on, or by `artidir serve` on a machine with no app; the helper channel's envelopes after a secret on the first line, over TLS that proves the machine's own key; a carrier the user runs brings the phone to it | `device` per device the user added; `guest` per guest instance it opens | [`spec/api.md` §1](spec/api.md#1-transport-neutral-envelope), [decision 40](docs/decisions.md#40-devices) |

The desktop host reaches the core only through the helper channel. Its Swift
client is generated from `spec/schemas/api.v1.json`, so the desktop, the MCP
host, and tests all exercise the same dispatcher and error mapping.

## 10. Performance budgets

These are initial targets on an Apple-silicon laptop, revised only with
measurements. [`docs/performance.md`](docs/performance.md) records the latest
measurement of each path, and names the paths not measured.

| Path | Budget |
|---|---|
| Cold start to interactive shell, 1,000-file workspace | < 1.0 s |
| Core helper round trip, small request | < 5 ms |
| `catalog.list` of a 1,000-entry folder | < 50 ms |
| Search results for a 10,000-entry index | < 30 ms |
| Content search over 1,000 Markdown files of ≤ 20 KB | < 300 ms |
| Open an app to first guest paint (single-file, 500 KB, warm container) | < 250 ms |
| A guest reads 1,000 small data files with `arti_read_many` | < 300 ms |
| Save acknowledgement for a 1 MiB JSON file | < 100 ms |
| External change to guest refresh | < 200 ms after the write settles |
| `catalog.agents` again, no file it shows changed | no file digested again: each is known by its identity, size, and time |
| Idle CPU with 5 guests mounted | ~0% (no polling) |

## 11. Failure model

- Every error that crosses a boundary is a typed reason from
  [`spec/api.md` §5](spec/api.md#5-errors); no free-text parsing.
- A save error never acknowledges. The guest keeps its candidate.
- An unavailable source (unmounted volume, deleted folder) stays listed with
  `available: false` and recovers on the next successful probe.
- Watcher failure degrades to explicit refresh with visible health; recovery
  is a bounded number of attempts, never an unbounded loop.
- The dirty-state guard blocks quit and window close while any guest holds
  unsaved input, or an editor holds edits it could not save; an editor saves
  its edits first, without asking. It is native UI and depends on no web
  content.
- A guest whose web content process hangs or crashes affects only its own
  container; the shell offers Reload.
- If the core helper exits unexpectedly, unsaved input stays in the guests
  and editors, and the app restarts the helper a bounded number of times
  (`HelperRestartMax`).

## 12. Versioning and evolution

| Surface | Version field | Rule |
|---|---|---|
| Manifest | `"arti": 2` | Only 2 is read; anything else is ignored. Unknown fields are preserved. |
| Guest bridge | MCP Apps `protocolVersion` on the wire | One guest protocol. |
| Core API | `apiVersion: 1` from `core.hello` | Additive changes only within a version. The desktop app and its core helper ship together. |
| CLI reports | `reportVersion: 1` | Additive only; goldens pin the shape. |
| MCP | Negotiated by `rmcp` | The 2026-07-28 stateless protocol is the target; earlier versions negotiate down. |

A breaking semantic change needs a new major version, a conformance diff, and
a decision in [`docs/decisions.md`](docs/decisions.md).

## 13. Deliberately absent

An account, a sync protocol, CRDT documents, a job runner or scheduler, an
embedded agent, outbound network from the core or the desktop host (but
for what follows), native code plugins, a rich-text
editor, a multi-file transaction, and a preview server separate from the
real guest sandbox. Each has a reason in
[decision 11](docs/decisions.md#11-refused).

The core sends no request, and the desktop host makes one kind of its own: a
release of the Mac app asks the project's feed whether a newer one exists,
once the user agrees ([decision 59](docs/decisions.md#59-mac-app-updates)).
A window that shows a core on another machine reaches it through the user's
own `ssh` ([decision 54](docs/decisions.md#54-cores-elsewhere)). A request
with a key the user named is sent by `artidir-keys`, a program apart that
starts the system's `curl` ([decision 53](docs/decisions.md#53-keys)).

## 14. What to revisit as the system grows

What waits for evidence is listed, each item with its trigger, in
[`ROADMAP.md` § Evidence-gated](ROADMAP.md#evidence-gated). One item needs
more said here, because it would change the system's shape:

- **Remote access.** A phone reaches the core through the device listener,
  on a Mac or on a machine with no desktop app
  ([§2](#2-system-context)), and a desktop window shows a core on another
  machine over a second transport for the desktop shell: the user's own
  `ssh`, which carries the helper channel
  ([`spec/api.md` §1.1](spec/api.md#11-a-core-on-another-machine)).
  What would still change the system's shape is a conflict
  UI for many writers. The disk must last: a serverless container's does
  not hold the store as specified, and a remote store is never a backend of
  the core
  ([decision 34](docs/decisions.md#34-outside-writers)).
