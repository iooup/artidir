# Capabilities

This file owns authority: who may do what to which Ref. It is one model
that every transport shares ([decision 4](../docs/decisions.md#4-one-policy-check)).

## 1. Model

```rust
pub struct Principal {
    pub kind: PrincipalKind,         // Shell | Guest | Cli | Mcp | Device
    pub id: String,                  // "shell", guest instance id, "cli", MCP client id, or device id
}

pub struct Capability {
    pub principal: Principal,
    pub grants: Vec<Grant>,
    pub hosts: Vec<String>,          // guest only: consented network host names
    pub agent: Option<Agent>,        // mcp and cli: the named agent it was started, or put, as (§3); grants nothing by itself
}

pub struct Grant {
    pub source: SourceId,
    pub root: Rel,                   // subtree root; "." for the whole source
    pub files: Vec<Rel>,             // optional exact rels of the source, below root; when non-empty the grant covers only these
    pub include: Vec<Pattern>,       // optional patterns relative to root
    pub exclude: Vec<Pattern>,
    pub ops: OpSet,
    pub proposes: OpSet,             // with `propose` in ops: the writes it proposes in their place (§2)
    pub makes: Makes,                // what `create` may make: Any, Files, or Folders
    pub outside_code: bool,          // whether what it writes or makes is kept out of every app's code, judged at the write
    pub app: Option<Rel>,            // a grant minted for an app: that app's folder, resolved; judged at the write by the folders above it
    pub bound: Option<Bound>,        // guest only: the folder or database request this grant answers (§4)
}
```

A create-only folder's grant makes files and never a folder, and the grant
that lets agents create apps makes app folders and never a loose file; every
other grant makes either. `file.create`, a tool's create,
`history.restore` with no base, an undo that makes again a file the
selection deleted, and `proposals.accept` of a proposed create make a
file ([`refs-and-storage.md` §8](refs-and-storage.md#8-history),
[§10](refs-and-storage.md#10-proposals));
`app.create` makes a folder.

Two kinds of grant are judged at the write, where the file lies, from
the folders above it as they are then, never as they were when the
grant was minted:

- A grant minted for an app — its `data/`, for its guest, a device
  given it, an MCP client's `edit`, and `artidir put`, or its code, for
  `code` — writes, makes, and deletes no file that a folder above the
  app's folder, up to its source's top, names as its entry. An app's
  `data/` and code are its own; the page of an app around it is not. A
  grant minted for an app at its source's top is asked nothing.
- A create-only folder's grant, a device's documents grant, and what the
  user let an app write in a bound folder (§4) write, make, and delete
  no file that a folder at or above it, up to its source's
  top, names as its entry, and none in the code of an app at or above
  it outside that app's `data/`: the folder named `data`, or another
  spelling of it only where the filesystem opens the same folder, by
  device and inode, as a volume that folds case does; on a volume that
  tells case apart, `Data/` is the app's code. Inside an app, the walk
  lets them make files only under its `data/`; a device's documents
  grant gets nothing at all, `data/` included, in an app or a folder
  that holds code that its mint finds, since the mint leaves it out
  (§3), and the walk keeps it to the `data/` of one that comes to hold
  code after. An
  app, to them, is a folder with its entry, or one whose valid manifest
  names an entry, there yet or not, which made later would load what
  they made, or holds an agent's card, whose files are its agent's
  instructions; a folder whose manifest is ignored refuses them as the
  walk cannot tell (below). A folder whose valid manifest only names it
  runs nothing, as a folder with no manifest runs nothing, and stays
  open to them.

A folder names a file as its entry by its manifest's entry, or
`app.html` where it has none, where that entry resolves, in any
spelling a filesystem may treat as the same. A write, a create, or a
delete that only such grants allow walks the folders above the file,
and passes when one of those grants' walks finds nothing: one that
finds the file named, or in an app's code, refuses it (`forbidden`,
with the detail the caller's grants give: `not_granted`, or
`read_only` where an app keeps the file read-only). An entry that is a
link reaching nothing could come to reach it, a folder on the way that
cannot be read could name it, and so could one whose manifest is there
and not valid — not JSON, too large, not a file, or of a version or a
shape the core does not read — whose entry the walk cannot read. A
folder whose entry is there and one the core will not follow, which
every other rule takes for no app, could be an app with its code: each
refuses the write too, in that folder and below it, as does anything
else the walk cannot judge, with detail `entry_unknown` to a caller
that may read the file and `not_granted` to any other. A write stopped
on the way says that it stopped. A `.json` file in the `data/` of an
app whose manifest is not valid is read-only, and its write or create
is refused `read_only` before the walk is asked; any other file there
meets the walk, and `entry_unknown`. `file.write`, `file.create`,
`file.delete`, the tools that save and delete, `history.restore`,
`history.undo`, `inbox.send`, and a proposal each meet the walk, and
`proposals.accept` judges it again by the proposal's level, and by
the app it names where it names one
([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)). Every
other grant writes such a file. A manifest absent when such a grant
made a file, and written later by the user to name it, makes it an
app's page by the user's own act, and the next write is judged by it.

Operations:

| Op | Allows |
|---|---|
| `list` | `catalog.list`, `catalog.search`, and `catalog.apps` results inside the grant; `source.list` |
| `read` | `file.read`, `artifact.inspect`, `artifact.reveal`, `app.entry`, `app.state`, `guest.open`, `catalog.agents`, `catalog.waiting`, `history.list`, `history.read`, `history.plan`, `proposals.list`, `proposals.read`, `diagnostics.list` |
| `write` | `file.write` (replace) of files the grant covers; `history.restore`, `history.undo`; `proposals.reject` of proposals for files the grant covers |
| `create` | `file.create` of absent files the grant covers; `app.create` of a new folder the grant covers; `inbox.send` of the file it makes, in the `data/` of an app whose `data/` the caller may write as a whole ([`api.md` §3](api.md#3-methods)); `waiting.answer` of the answer it makes in the app's outbox |
| `delete` | `file.delete` of files the grant covers; `waiting.prune` of the settled answers it removes from the app's outbox |
| `watch` | `watch.subscribe` for covered Refs |
| `open` | ask the shell to open a covered Ref (bridge `arti_open`) |
| `mount` | `source.mount`, `source.unmount`, `source.setMain`, `consent.grant`, `consent.revoke`, `consent.bind`, `consent.unbind`, `consent.bindDatabase`, `consent.unbindDatabase`, `consent.bindKey`, `consent.unbindKey`, `consent.catalog` |
| `prefs` | `prefs.get`, `prefs.set`, `access.get`, `access.set`, `state.get`, `state.set`, `devices.get`, `devices.add`, `devices.renew`, `devices.set` |
| `propose` | `file.write`, `file.create`, `file.delete`, and the tools `arti_save`, `arti_delete`, and `arti_update_app`, by a named agent, in place of the `write`, `create`, or `delete` its grant's `proposes` names: the change is judged as that write would be, and kept as a proposal, the file unchanged (§2, [`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) |
| `query` | `arti_query`: a statement that reads the database at the Ref, and no read of the file's bytes |

Each method of [`api.md` §3](api.md#3-methods) is in the row of the op it names there. Those it names none for are in no row: `core.hello`, `core.contract`, `watch.unsubscribe`, `diagnostics.report`, `guest.close`, `guest.folder`, and `guest.key` check what that section says of each; `proposals.accept` takes the op of each proposal's write, create, or delete; and `tool.call` takes each tool's.

A grant that holds `propose` holds no `write`, `create`, or `delete`:
minting turns each it would give into `propose` of it, and keeps every
other op as it was. A named set's capability holds no write that
reaches into a place its set proposes: each grant that writes, creates,
or deletes, and is no grant to propose, excludes every such place below
its root, with all below it, by the place as written and as it resolves,
and the root of every grant to propose writes below its root; one whose
root lies within what a grant to propose writes covers holds none. The
grant of `createApps`, which makes only folders, is not fenced
([`mcp.md` §2](mcp.md#2-grants) says what it makes, and where). An
app, or a create-only folder, at or under a place holds `propose` of
each write of the kind the place's entry names, whatever other entry
would give it ([`mcp.md` §2](mcp.md#2-grants)).

## 2. Check

```rust
pub fn check(cap: &Capability, op: Op, r: &Ref) -> Result<(), Denied>
```

- Pure and total: no I/O, no globals. Symlink safety is enforced separately by
  `core/fsroot`; `Check` works on canonical Refs.
- Returns `Ok(())` or a `Denied` carrying reason `forbidden`. A capability
  lasts until it is revoked or its principal ends; none expires.
- A Ref is covered by a grant when its source matches, its rel is `Root` or
  below it, it is in `Files` if `Files` is non-empty, it matches `Include` if
  present, and it matches no `Exclude`.
- **Fold what denies; match exactly what allows.** `Exclude` patterns and
  protected names (`arti.json`, `app.html`, an app's entry) match after
  Unicode case folding and canonical decomposition (NFD), so they catch every
  spelling a filesystem may treat as the same name. `Root`, `Files`, and
  `Include` match bytes exactly. An exclude denies a rel that matches it as
  written or after folding both sides (NFD, case folding, NFD), and a
  folded `?` takes one character with the combining marks that follow it.
- **Check what was opened.** For an operation that opens an existing object,
  the dispatcher checks the requested Ref before the open and the resolved
  Ref that `core/fsroot` reports after it
  ([`refs-and-storage.md` §3](refs-and-storage.md#3-secure-resolution)).
  Both must be covered; otherwise the result is `forbidden` and nothing is
  read or written.
- Denial is the default. Grants only add.
- **Propose is no write.** `check` for `write`, `create`, or `delete`
  never passes on `propose`. `check_propose(cap, op, r, makes)` passes
  for a named agent alone, by a grant whose `proposes` holds `op`, that
  covers `r` for `propose`, and, for a create, may make what is made.
  The dispatcher lets `file.write`, `file.create`, and `file.delete`
  through on it once `check` refused the op, and every other method that
  changes a file asks for its own op alone; the handler judges the write
  with `check_propose` on the Ref asked for and on what it resolves to,
  as a write is judged with `check`, and keeps a proposal in its place.
  A caller that may write, or that proposes nothing, is answered as a
  write is, with no more than one more look at its grants in memory.

Every core RPC method names its required op in
[`schemas/api.v1.json`](schemas/api.v1.json). The dispatcher calls `Check`
before the handler runs; a handler that needs a second Ref (for example
`guest.open` reading the manifest and the entry) checks each one.

## 3. Principals and minting

| Principal | Authenticated by | Capability |
|---|---|---|
| `shell` | The desktop app: owning the core helper's standard input ([`api.md` §1](api.md#1-transport-neutral-envelope)); `artidir device` owns a helper of its own in the same way, and calls nothing but `devices.*` ([`cli.md` §1](cli.md#1-verbs)) | All ops on every configured source, including `mount` and `prefs`; a request on an unavailable source answers `unavailable`. `prefs` on its own settings in machine state too, which no source holds, so a core with no source still answers its `state.*`, `prefs.*`, `access.*`, and `devices.*` ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)); nothing else comes with no source |
| `guest` | Desktop bridge host: a message relayed from the guest frame's exact `event.source`, received from the main frame of that instance's own web view in the private content world ([`bridge.md` §1](bridge.md#1-transport)) → instance id | The app contract (§4). Never visible to the guest. |
| `cli` | Being the local process | `read`, `list` on each directory or file named on the command line; `create` of the destination tree for `scaffold`; `create` or `write` of the file named to `put`, only inside the `data/` of the app that holds it, under the §4 rules, and `propose` of those in their place for `put --propose --as <name>`, refused when the Agents settings hold no set by that name ([`cli.md` §1](cli.md#1-verbs)); `delete` of the file named to `delete`, under the same rules, but never a receipts file that the outbox of an app whose `data/` holds it names, as named or where links take it, and `propose` of it in its place when the mint names an agent to propose as, though the command line has no `delete --propose`; for `take` and `settle`, what `get` on the app named and `put` on the receipts file its valid manifest names would mint: `read`, `list` of the app, and `create` or `write` of that one file, never a delete ([`cli.md` §2.4](cli.md#24-taking-and-settling-an-outbox)) |
| `mcp` (stdio) | Being spawned by the local user's MCP client | From its grants ([`mcp.md` §2](mcp.md#2-grants)), and nothing by default. Every grant includes `read` and `list` of what it covers (for editing and changing an app, its whole folder): every source with `readAll`; each folder shown to agents; each visible app's folder, with `watch` on its manifest and entry; `write`, `create`, `delete` in the `data/` of each app agents may edit, under the §4 rules; `write`, `create` of files outside `data/` in each app agents may change, never inside `data/` and never a delete (a write to `arti.json` must be a valid manifest); `create` of new files directly inside each create-only folder, never `arti.json` or `app.html`, or a file a manifest names as its entry (§1); `create` of new app folders directly inside `main:apps` when agents may create apps, each new app joining these grants as visible, editable, and changeable. Started `--as <name>`, its grants are that agent's set alone, and none when the settings hold no set by that name; its writes carry the name as `by`; where its set gives an app's `edit` or `code` as `"propose"`, it holds `propose` of each write those would give, and an app it makes where its set proposes joins as a proposer there. Manifests never widen it. |
| `mcp` (HTTP) | Bearer token from `--token-file`, compared in constant time; loopback only | Same as stdio. Remote exposure is out of scope ([`mcp.md` §6](mcp.md#6-security)) |
| `device` | The device listener ([`api.md` §1](api.md#1-transport-neutral-envelope)): a connection's first line carries a secret whose SHA-256 digest matches, compared in constant time, a device's in `devices.json` while the listener is on; loopback only | From its record ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)), minted when it authenticates, where a record of `everything` names each app found in `main` then, documents in `main`, and every mounted source, to read and for documents, under every rule here, and an app of `main` made since joins as the device looks at it: `read`, `list`, `watch` on `main`, and on each mounted source the user let it read that is a source now, whose root is open, and that does not touch machine state — one that is machine state, lies in it, or holds it where a Ref reaches — and, of those, the documents grant below in each the user let it write documents in, never another write there, so a guest it opens there writes nothing; `write`, `create`, `delete` in the `data/` of each app in `main` the user let it write, under the §4 rules; with `documents` in `main`, and in each mounted source its record names for documents that it reads and that does not touch `main` — is not the workspace folder, does not lie in it, and does not hold it where a Ref reaches — `write` and `create` of Markdown and text files (`.md`, `.markdown`, `.txt`, as written) in that source, outside every app folder, agent folder, folder whose valid manifest names an entry not there yet, and folder whose `arti.json` is ignored found when it is minted ([`format.md` §1](format.md#1-artifacts), [§3.1](format.md#31-agent-cards)), and every hidden name, never `arti.json`, `app.html`, or a file a manifest names as its entry (§1), never a file coding agents read by name as their instructions — `AGENTS.md`, `AGENT.md`, `CLAUDE.md`, `CLAUDE.local.md`, `GEMINI.md` — in any spelling and at any depth, never a file at that source's top, never a folder, never a delete. The walk of the source that finds the app folders is bounded as every walk is ([`limits.md`](limits.md): `ScanMaxDepth`, `ScanMaxEntries`); a folder it cannot list or classify, or whose entry the core will not follow, is left out with all below it, and when it stops at its bounds, or the source's own folder is one it leaves out, no documents grant is minted there, since an app it did not reach would not be left out. Nothing on any other source; never `mount`, `prefs`, or `open` ([decision 40](../docs/decisions.md#40-devices)). `history.list` gives it the records it may read, in `main` and in each source it was given, made under the folder that source is now, `history.read` the kept bytes of a revision of a file it may read, and `history.plan` what an undo would do to each file it may read; `history.restore` and `history.undo` write as its own calls would, each file judged by the check its `file.write` or `file.create` would meet, and an undo removes a file only when a run it selects made it, the file is as that run left it with no write recorded on it since, and it lies in the `data/` of an app it may write, where it holds `delete`; `inbox.send` sends only to an app whose `data/` its grants cover as a whole, one it was given or one inside such an app's `data/`, and then as its `file.create` of that file would, never by its documents grant; `file.delete` is never its ([`refs-and-storage.md` §8](refs-and-storage.md#8-history), [decision 54](../docs/decisions.md#54-cores-elsewhere)) |

Hosts mint the `cli`, `mcp`, and `device` capabilities through one API of
the core — `mint_cli { named, put, delete, propose }`, `mint_mcp { read_all, read, apps,
edit, edit_everywhere, code, create, create_apps, agent, propose_edit,
propose_code }`, and `mint_device { id,
name, everything, apps, documents, sources, document_sources }`, whose fields are the command line's arguments,
the settings and flags of [`mcp.md` §2](mcp.md#2-grants), and a device's
record — `take` and `settle` name the app as `named` and its receipts file
as `put` — so the CLI, the MCP host, the device listener, and the
conformance runner grant the same for the same words. The apps "at or under" a Ref are those found when the grants
are minted, by a scan bounded like any other; an app made afterwards joins
when the grants are minted again, or at once when the agent made it itself.
The same API answers which apps a set of grants makes visible
(`visible_apps`), so the MCP host exposes exactly the apps the core grants.
The core helper channel serves one host principal and the guests it
opens: the `shell` over the helper's standard input, or one `device` on
each connection of the device listener
([`api.md` §1](api.md#1-transport-neutral-envelope)). A device's
capability ends with its connection, and so do its guests'; any change to
its record ends the connection (§5).

Every window of the native shell uses the one `shell` principal: its windows
are trusted code in one process, and no web content in them can reach the
helper channel ([decision 14](../docs/decisions.md#14-the-mac-shell)).
The shell's authority is its capability, not its list of methods, so it may
hold one no window calls, such as `app.entry`. If the desktop app is
sandboxed, or web content can reach the helper channel, its methods narrow
to those a window calls.

## 4. App contracts

`core/guest` derives a guest's capability from the app folder at Ref `A`
([`format.md` §2](format.md#2-what-an-app-may-do)):

| Grant | Root | Ops |
|---|---|---|
| Its folder | `A` | `read`, `list`, `watch` |
| Its data | `A/data` | `write`, `create`, `delete` — only while the manifest is valid or absent ([`format.md` §7](format.md#7-validation)), and never for a `.json` file whose mapped schema is unavailable, nor, for its guest, for a database of the app's own or a file SQLite keeps beside it ([`format.md` §3.11](format.md#311-databases)) |
| Opening | the app's source | `open`: the shell opens the Ref under that artifact's own contract, so opening grants nothing |
| Each bound folder | the folder the user bound to a request of its manifest (§5) | `read`, `list`, `watch`; and `write`, `create`, `delete`, in a grant apart, where the request asks to write and the user agreed to that, as below |
| Each database | the file in the app's own `data/` that a request of its manifest names, or the file the user bound to one (§5) | `query`, `watch`, and `watch` of its write-ahead log — by this grant never `read`, `write`, `create`, or `delete` |

- `Hosts` holds the consented host names from the manifest's `network`
  list (§5); it is empty without consent.
- A bound folder's grant carries the name of its request in `Bound`, as
  the bindings stood when the instance opened. A tool call that names a
  request ([`bridge.md` §4](bridge.md#4-tools)) is resolved from that
  grant and nowhere else, and then checked like any other Ref. A bound
  folder may lie in another source, hold other apps, or hold this one;
  the grant reads it all the same. It holds no
  `open`: the folder form of `arti_open` checks `read` on the file
  instead, and opens no page, so a guest that names a Ref in the app form
  learns nothing of where the folder is, and no app starts another ([decision 38](../docs/decisions.md#38-app-folders)).
- **Writing in a bound folder.** Each write, create, and delete is judged
  where the file lies, by the walk of §1: in an app, only below its
  `data/`, and never a file that a folder names as its entry. Nor does one
  reach, in any spelling:
  - a hidden name, `arti.json`, `app.html`, or a file coding agents read by
    name as their instructions (`AGENTS.md`, `AGENT.md`, `CLAUDE.md`,
    `CLAUDE.local.md`, `GEMINI.md`), at any depth;
  - anything in a folder that holds an agent's card and is no app, its
    `data/` included: what is there, the agent runs by;
  - in the `data/` of another app, its outbox folder, its receipts, its
    waiting file, its inbox folder, or a database of its own with the files
    SQLite keeps beside it. What asks an agent for something, or answers
    for the user, comes from that app's own page or from the user;
  - a database, wherever it lies: a file that begins as every SQLite 3
    database does, or one named as a file SQLite keeps beside such a file
    ([`format.md` §3.11](format.md#311-databases)). One that cannot be read
    now is not written.

  Each is `forbidden`. A `.json` file in an app's `data/` meets that app's
  schemas and shapes, and `DataMaxFiles` counts there. A replace and a
  delete name a base revision, and a create replaces nothing; it makes a
  file and never a folder. The app's own folder stays under the grants
  above, wherever the bound folder is, so a folder that is, or lies in, the
  app's own is written by none of this. History names the app
  ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)). What another
  program runs from a folder the user chose — a script there, a site's
  page — is a file like any other: the question says that the app may
  change what is there.
- A database's grants carry the name of its request in `Bound` too, and
  `arti_query` is resolved from them alone. The file is the one at that Ref
  and nothing a link there leads to: a link is refused (`forbidden`,
  `detail: "link"`). The core gives its host the path and the file's
  device and inode, which the program that opens it checks
  ([`query/README.md`](../query/README.md)).
- A list the user gave the app (§5) is no grant. The core reads it for
  the guest at each `arti_waiting` call
  ([`bridge.md` §4](bridge.md#4-tools)) under `read` and `list` on
  `main:apps`, which it holds for that call alone, and the guest's other
  grants, so nothing else the guest calls reaches what the list was read
  from, and nothing the guest may read itself takes the list further.
- The entry HTML itself is read by the host to build the frame, not by the
  guest.
- A guest that a `device` opens holds the contract above, bounded by that
  device ([decision 40](../docs/decisions.md#40-devices)):
  its data grant only when the device holds the data grant of that app;
  a bound folder only where the device reads that folder, so a folder in
  `main` for every device and one in a mounted source for a device given
  that source, and it writes in none; a database only where the device reads its file; no
  consented host, whatever the user granted the app on the
  Mac; and no list. The contract `guest.open` returns to a device describes
  that guest: `data.writable` as it holds it, `network.consent`
  `required` when the app asks for hosts, each request for a folder or for
  another program's database `granted`
  where it holds it and `required` where not, each request to write in a
  folder `required`, and each list
  `required`. Whether such a page may reach a host is for the device's own
  window to decide, without the Mac: a yes given on the Mac does not carry
  over.
- A guest of the past, one `guest.open` opened with `at`, holds `read`
  and `list` in its folder and in each folder bound to it, and nothing
  else: no data grant, no writing in a bound folder, no `open`, no `watch`, no host, no database, and no key bound,
  whatever the user granted the app; its reads read its moment
  ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)). A device's
  is bounded by that device as above.
- A standalone `.html` file opened as a page gets `read` on that one file and
  nothing else.
- `list` for a guest returns only Refs its read grant covers.

## 5. Consent, revocation, and contract changes

- Destroying a guest instance revokes its capability immediately.

### Consent, and the folder it is held for

- **Network consent.** `consent.grant {ref}` records that the user accepts
  the host names the app at `ref` requests; `consent.revoke {ref}` removes
  the record. A record is machine state
  ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state))
  keyed by the app's Ref and the exact list of host names, and held for
  the app's folder (below). A different list needs consent again.
  Granting or revoking consent is a contract change (below).
- **The folder a record is held for.** An app's record keeps the
  identity of the folder its hosts, bound folders and databases, and keys were given to, as a
  list keeps its own: its inode and its birth time, read from the folder
  the core opened at the app's Ref. They give nothing while the folder
  there has another identity, so a folder removed and made again there,
  by any program, is asked again, and the folder they were given to gives
  them again when it is back at that Ref. Where the system gives no birth
  time for the app's folder, they give nothing, and a grant or a binding
  there is refused (`unsupported`). A grant or a binding for the folder
  now at the Ref, when the record is held for another, first takes from
  the record the hosts, folders, databases, and keys given to that one, so nothing the user
  gave the folder that was there passes to this one; its lists stay,
  each under its own identity. Taking hosts, a folder, a database, a
  key, or a list back never reads the contract, so it holds whatever is at
  the app's Ref then, and changes no identity; nor does giving a list. The
  writing in a folder is taken back alone only where a contract can be
  read, and with its folder anywhere. Only the folder they were given to ends a binding: a manifest
  read in another folder at the app's Ref ends none. A record that
  holds no identity gives nothing and is left as it is: the app is asked
  again, and a yes starts the record over for the folder now at the Ref. A
  folder moved into place, or given an earlier birth time by a program
  writing the disk directly, is outside this model: such a program could
  change the consent file as well
  ([decision 53](../docs/decisions.md#53-keys)).

### A folder the user binds

- **Folders.** `consent.bind {ref, name, folder, write?}` records that the
  user chose `folder` for the request `name` of the app at `ref`
  ([`format.md` §3.3](format.md#33-folders)); `consent.unbind {ref, name}`
  removes the record. `write` is the user's answer to a request that asks
  to write there as well: `true` lets the app, `false` keeps it to reading
  and is not asked again, and without it the writing is still to be asked.
  It is for that folder alone, so choosing another asks again; refused
  (`invalid_params`) for a request that asks for no writing; and it ends
  when a valid manifest stops asking. Binding the same folder with another
  answer changes the answer: a yes taken back ends the writing at once for
  every guest of the app that is open, and its reading stays. The record is machine state beside the app's network
  consent, keyed by the app's Ref and the name and held for the app's
  folder (above), and holds the folder's Ref: never a native path. `name` must be one the app's manifest asks
  for, and `folder` an existing folder of a mounted source, as the shell
  may read it; anything else is refused and records nothing. A binding
  whose name the manifest no longer asks for grants nothing, and the core
  ends it when it next reads that manifest and finds it valid: a request
  removed and added again is asked again. A manifest that is missing or
  not valid asks for nothing and ends no binding. The desktop
  shell asks when an app opens with a request no folder is bound to, or
  one whose writing is still to be asked, once
  for each app and request in a run, offering the folders artidir shows. A
  question that asks for both takes a yes to reading alone, and letting the
  app write is never the default. The inspector chooses, changes, or takes
  back a folder, and the writing apart from it, at any time.
  Binding and unbinding are contract changes (below), and neither touches the
  app's network consent, nor it them. Unlike other contract changes,
  taking a folder back does not wait for a dirty guest: the core ends
  that grant at once for every guest of the app that is open, since
  losing a folder it reads loses none of its input. Choosing another
  folder for a name ends the old one the same way, and a guest holds the
  new one once it opens again.

### A database the user binds

- **Databases.** One in the app's own `data/` is a file the app reads, and
  asks for no consent ([`format.md` §3.11](format.md#311-databases)). For
  another program's, `consent.bindDatabase {ref, name, file}` records that
  the user chose `file` for the request `name` of the app at `ref`, and
  `consent.unbindDatabase {ref, name}` removes the record. It is held,
  ends, and is taken back as a folder's binding is, and a request whose
  manifest comes to name a file of the app's own ends it too. `file` must
  be a regular file of a mounted source that begins as every SQLite 3
  database does; anything else is refused and records nothing. The question
  names the app and the file, and says that the app may read everything in
  it, that it writes nothing there, which hosts and folders the app already
  has, and that the program that writes it may have to wait a moment while
  the app reads.

### A key the user binds

- **Keys.** `consent.bindKey {ref, name, key}` records that the user
  bound their key `key`, a name `artidir-keys` keeps for a key in the
  system's keychain, to the key request `name` of the app at `ref`
  ([`format.md` §3.9](format.md#39-keys)), at the host the manifest names
  for it then; `consent.unbindKey {ref, name}` removes the record. The
  record is machine state beside the app's network consent, keyed by the
  app's Ref and the name and held for the app's folder (above), and
  holds the user's name for the key, never the key. The question names the
  app, the host, and the key, and says that the app may use the key at
  that host for as long as it stays bound, and that whatever the key may
  spend or change there, the app may. `name` must be one
  the app's valid manifest asks for; anything else is refused and
  records nothing. A binding grants nothing while the manifest names the
  request at another host, and the core ends it when it next reads that
  manifest and finds it valid, as it ends one whose name the manifest no
  longer asks for: a request moved to another host, by whoever writes
  the manifest, is asked again, so a key never reaches a host it was not
  bound at. A manifest that is missing or not valid ends none. A key is
  given to the app's page on the same judgment of where the page lies as
  a list (below): a page a link takes out of the app's folder, one in
  another app's `data/`, or one in a folder another source is, is given
  none, a yes to it is refused as a list's is, and a refusal the core
  judged ends the binding. The desktop host asks `guest.key`
  before each request a guest sends with a key
  ([`api.md` §3](api.md#3-methods)): the core answers it only for a
  guest the desktop shell opened, from the folder now at its app's Ref,
  while the user's consent to the app's exact list of hosts holds and
  the binding gives the key at a host the guest may reach. A guest opened
  before that consent reaches no host, so it sends with no key until it
  opens again; taking the consent back keeps the binding and sends with
  it no more. A guest a device opens holds no key, nor does a view in an
  MCP Apps host. Binding and unbinding a key are contract changes (below),
  and touch neither the app's network consent nor its folders.

### A list the user gives

- **Lists.** `consent.catalog {ref, name, granted: true}` records that
  the user gives the page of the app at `ref` the list `name` its
  manifest asks for ([`format.md` §3.6](format.md#36-lists-a-page-may-be-given));
  `granted: false` removes it. The record is machine state beside the
  app's network consent and bound folders, keyed by the app's Ref and the
  name, so a copy of the folder, or the app under another name, holds
  none. With each list it keeps the identity of the app's folder, read
  from the folder the core opened to give it: its inode and its birth
  time, not its device, which a mount assigns. The contract gives the
  list only while the folder it opened at the app's Ref has that
  identity, so a folder removed and made again there, by any program,
  the core included, is asked again, and the folder given the list
  gives it again when it is back at that Ref. A page reads the list
  only while the folder at its app's Ref is the one it was opened from:
  the page of another folder, opened before the folder given the list
  came back, reads nothing. `app.state`, which the shell asks with the
  app's Ref alone, judges the folder now at that Ref, so it may tell
  such a page that the list is given; the page's read is refused all
  the same. `guest.open` reads the page by path once it has read the
  folder's identity: only a program on the disk that moves folders at
  the Ref between the two reads stands between them, and such a program
  can write the page itself. Where the system gives no
  birth time for the app's folder, no list is given: giving one is
  refused (`unsupported`), and its contract says the list is not given,
  with `refused: "identity"`. A list recorded without the folder's
  identity gives nothing. Giving a list at a Ref replaces what the
  record held under its name there, for whichever folder. No write,
  create, delete, restore, undo, prune, or seed reads the record for
  its lists or ends one, and none is refused on its account.
  `app.create` and `arti_update_app` read the app's contract after
  their write, to give its issues, and that read, as every read of a
  contract on the Mac, ends a list whose request the same folder's
  valid manifest no longer makes, as it ends a binding, and one a
  refusal judged of where its page lies refuses (below); neither is
  refused for it. A
  list recorded for a folder no longer at its Ref gives nothing, and
  stays until the user takes it back. To give a list, `name` must be one the app's valid manifest asks
  for; anything else is refused and records nothing. No list is given to
  an app whose entry is a link, or lies through one, to a file outside
  the app's folder, or to a file in its `data/` other than one the
  manifest names there: whoever may write where it leads writes the
  app's page, under that folder's grants or the app's data grants and
  not its code's, so the user's yes to the app is no yes to that page.
  An entry that is missing, not a file, or a link that reaches nothing
  when the folder is read makes the folder no app: no contract is read,
  and giving a list there is refused (`unsupported`). An entry the
  system refuses to read fails the folder's read, and giving a list
  answers that failure (`unavailable`). An entry found then that cannot
  be reached as the contract is read counts as leading out. Giving one
  to an app whose entry leads out is refused (`forbidden`, detail
  `link`, with the entry's Ref), and a list recorded for the app gives
  nothing while its entry leads out: its contract says the list is not
  given, with `refused: "link"` (said before any other reason),
  `app.state` says it is not given, and the page's read is refused as
  one not given. A
  manifest that is a link is ignored
  ([`format.md` §7](format.md#7-validation)), so it asks for no list. No
  list is given to an app whose page, its entry where it resolves, lies
  in another app's `data/` at any depth along that path, in any spelling
  a filesystem may treat as `data/`: its folder is that `data/` or lies
  in it, or its entry, by name or through a link inside its folder,
  lies in the `data/` of an app inside it, and that app's page writes
  this one under its data grants.
  Two layers keep a page from lying where another source writes it.
  The overlap rule refuses what a mount or a table can tell: no mount,
  `source.setMain`, or `--source` takes a folder that is, lies in, or
  holds another source's, and no table keeps one
  ([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)). What
  neither can see, the core judges across sources at each read of a
  contract that asks for a list: a folder moved on disk into another
  source's after a table opened it, which that process reaches under
  both until it opens the source again; a source the system names by a
  path of its own, as a bind mount on Linux; and a source whose folder
  the system gives no path for now. An app in a source whose folder
  lies inside that `data/` lies there too, in whichever source the core
  finds it: the core finds where one source lies in another by the
  paths the system gives for both folders, and the folder it finds
  there must be the source's own, by device and inode; while another
  source is mounted, an app in a source whose own folder has no path the
  system gives, or cannot be read now, is given no list. A source that
  reaches the app by a path of its own, as a bind mount on Linux does,
  is not found by this rule; on the page's path, the next finds it.
  What the core cannot judge of where an app lies counts as lying
  there: a folder on the way that cannot be opened or classified now,
  one whose files are not downloaded, or one whose entry cannot be
  read now, say, is never taken for no app there, though it is no app
  to every other rule. It refuses the list, ends none, and never keeps
  the contract from being read. An entry in the app's own `data/` is not
  in another's: its page never writes its entry. Giving one is refused
  (`unsupported`), and its contract says the list is not given, with
  `refused: "data"`. No list is given to an app whose page, where its
  entry resolves, lies in a folder that another source is, below the
  app's folder and at or above the page's: there the page is written
  under that source's grants, and nothing in that source knows it is an
  entry. Each folder on the way is compared with the folder each other
  source holds open, by the device and inode it had when that source
  opened, never by path, so a folder reached at two paths is one
  folder, a bind mount of it included; one on the way that cannot be
  opened counts as lying there.
  A source whose folder is at or above the app's reaches the app as an
  app, whose walk reads its manifest, and takes nothing from it. Giving
  one is refused (`unsupported`), and its contract says the list is not
  given, with `refused: "source"`. Taking one back
  never reads the app's contract, and is never refused for its name,
  for the state of the folder at `ref`, its `data/`, or its manifest,
  nor because no app is at `ref`: it removes what the record holds
  under `ref`, and under the folder `ref` resolves to where it opens
  now, if anything, and gives the `contract` only where one can be
  read now. A record whose Ref differs from `ref` only in case or in
  Unicode normalization is taken back too, whether or not the folder
  tells them apart. A list whose name the manifest no
  longer asks for gives nothing, and the core ends it as it ends a
  binding: a request removed and added again is asked again, and a
  manifest that is missing or not valid ends none. A refusal judged of
  where the page lies, `link`, `data`, or `source`, ends each list given to the
  folder, in the same reads, so no list comes back to a page someone
  else wrote meanwhile: once its cause goes, the user gives the list
  again. An entry that cannot be reached now, and a folder on the way
  that cannot be judged, end none, nor does `identity`, under which no
  list is given; a device's read of a contract ends none. Only the
  folder a list was given to ends it: a manifest read in another folder
  at the app's Ref ends no list given to the folder that was there.
  `waiting` reads the apps in `main:apps`, and the app's Ref names it in
  its own source, so the record keeps, with each list, the folder `main`
  was and the folder the app's source was when the user gave it, and a
  list gives nothing while either is another folder, however it came to
  change: a `source.setMain`, an unmount that could not clear its
  records and a mount again under the same id, or another program
  writing `sources.json`. A list recorded without the source's folder
  gives nothing. A source's folder is known by its path as `sources.json`
  writes it, not as it resolves: a link at that path pointed elsewhere,
  or another volume mounted there, reads as the same folder. A
  `source.setMain` ends no list given to an app in a mounted folder: it
  gives nothing while `main` is another folder, and gives again when
  `main` is the one it was given for and the app's folder is the same.
  These rules judge where the page's entry lies, and leave open who
  else can write what the page runs:
  - A refusal counted for what could not be judged hides a list and
    does not end it. Once the core can judge the page again, the list
    given before is read again, by the page as it then is, whoever
    wrote it meanwhile.
  - The rules judge the entry file where it resolves, which no grant
    minted for an app inside the app writes (§1), not what the page
    loads. A page that runs a file it does not own (a file in its
    `data/`, which a create-only folder there may add too, another
    file of an app inside it, or a file of a source whose folder lies
    in its folder) gives its list to whoever writes that file.
  - A source whose folder lies in another app's `data/` by a path of
    its own, as a bind mount on Linux, is not found by the data rule,
    which finds sources by their paths: that app's page writes this
    one's, and the list is given.
  - `refused: "source"` tells whoever may inspect the app that a
    source's folder lies on the page's path.

  A list is no grant in the guest's capability
  (§4): the page asks for it through the bridge, and each time it asks,
  the core reads the record again, so a list taken back is not read
  again by a guest already open. Giving a list and taking it back are
  contract changes (below), and neither touches the app's network
  consent or its bound folders, nor they it. Only the desktop shell
  gives a list. Its question names what the page will read: every app's
  questions, with whether each was answered and how its answer ended,
  and not this app's alone. For an app whose manifest asks for hosts, it
  names the hosts, to which the page could send what it reads, and the
  network question of an app given a list names the list in turn. When
  agents may change the app's code, it says that an agent could have the
  page copy what it reads into the `data/` the agent may read
  ([decision 38](../docs/decisions.md#38-app-folders)).

### When a grant ends or a contract changes

- A watch a guest made ends with the grant it was made under, unless
  what the guest still holds covers it: a folder taken back or changed,
  or a source unmounted, ends the guest's watches there, and its watches
  on its own folder go on.
- A contract change that reaches a guest while it is starting is taken up
  once it runs: a start under way never keeps what the user took back
  meanwhile.
- When the manifest's revision changes, the host re-derives the contract. A
  **clean** guest is destroyed and re-created with the new contract. A
  **dirty** guest keeps its old contract until the user saves or discards, and
  the shell says the app changed on disk.
- Unmounting a source revokes every grant on it and closes guests inside it
  (after the dirty-state guard). The core ends those grants itself, for
  every guest still open: the guests inside the source, and the bound
  folders that lie in it for guests elsewhere. So does any other change
  of a source's folder: `source.setMain` to another folder, or
  `sources.json` changed by another process.
- MCP HTTP tokens are read at start; rotating the token file requires a
  restart.

### A device's connection

- **Devices.** The device listener reads `devices.json` again as each
  request starts to run, before each notification, and on the
  connection's turns ([`api.md` §1](api.md#1-transport-neutral-envelope)).
  A device whose record changed in any way — renamed, a new secret,
  everything or an app given or taken back, documents turned on or off, a
  folder given or taken back, documents in a folder given or taken back —
  or is gone, or a listener turned off, has its connection ended: what it
  sent that has not started never runs, no notification is written to it,
  and a request already running stops at its first step once the listener
  has seen the change. Every request that began is answered, its reply
  written within `GuestRequestMaxSecs` of then, or the connection is cut.
  Then its guests close and its capability ends, and it starts over under
  its new record when it connects again. A device's apps are `main:` Refs,
  and its documents were given in the folder `main` was: `source.setMain` to
  another folder takes both away, before the folder changes, with the
  other `main:` records
  ([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)). What a
  device given everything holds changes with `sources.json`, so a change
  to that file ends its connection as a change to its record does. A mounted
  source a device was given, to read and to write documents in, is taken
  from its record before
  `source.unmount` removes the source, so a folder mounted later under
  that id is no device's until the user gives it, but one given
  everything. Documents a device was
  given in a mounted source stay in its record when `main` becomes
  another folder, and give nothing while that source touches the new
  one. A folder the user takes back from an app, or changes for another,
  ends in each guest of the app a device has open: the listener judges
  their folders against `consents.json` where it reads `devices.json`
  again, and the connection stays.

## 6. Budgets

A guest's `list` and `read` calls share the core with the shell. To keep a
guest from starving the active window, the bridge host enforces
`BridgeInFlightMax` per instance and runs guest requests at lower priority
than shell requests in the dispatcher queue. The core helper never lets
guests' requests hold all of its workers: one is always left to the shell,
so guests whose reads are stuck on a slow disk cannot freeze it. A guest's
request runs at most `GuestRequestMaxSecs` from when a worker takes it up;
past that it stops at its next step and is answered `unavailable` with
`detail: "deadline"` ([`api.md` §5](api.md#5-errors)). On the device
listener, the device's own requests run under the same deadline as its
guests', and a connection holds at most `DeviceGuestsMax` guests.
