# Core API v1

This file owns the core's JSON-RPC API that every host calls. The
machine-readable method table is [`schemas/api.v1.json`](schemas/api.v1.json);
through `cargo xtask gen` it is the source for the Rust API types and the
Swift client. Where this prose and the table disagree, fix both. The MCP
tools' inputs are not generated from it: [`mcp.md` §3](mcp.md#3-tools) owns
them.

## 1. Transport-neutral envelope

Requests, responses, and notifications are JSON-RPC 2.0 objects. The core's
dispatcher takes an already-authenticated principal plus a request and
returns a response:

```rust
impl Dispatcher {
    pub fn call(&self, ctx: &Ctx, principal: &Principal, request: &str) -> Response;
    pub fn notifications(&self, principal: &Principal) -> Receiver<Notification>;
}
```

The dispatcher is synchronous and safe to call from many threads. `ctx`
carries a deadline and cancellation. A panic inside a handler is caught and
answered as `internal` with a correlation id; it never takes the process
down ([decision 22](../docs/decisions.md#22-rust)).

A call is one JSON-RPC 2.0 object. Text that is not JSON, a batch (an
array), `jsonrpc` other than `"2.0"`, a method that is not a string, and an
id that is not a string, number, or null are `invalid_request`, answered
with a null id when the request's own cannot be read. Params are an object,
and absent params are `{}`. A request without an id is a notification: it
runs and gets no reply. The dispatcher then refuses a request at the first
step that fails, in this order: an unknown method (`unknown_method`); a
principal the method does not list (`forbidden`), before anything about the
params is revealed; params that fail the schema (`invalid_params` with a
`pointer`, but `invalid_ref` for a value the schema types as a Ref); a Ref in
no configured source or against the grammar (`invalid_ref`); a capability
that does not cover the method's op for each Ref the params name, or for any
Ref when they name none (`forbidden`); then the handler runs.

- The desktop host spawns the bundled binary as `artidir core --stdio` and
  exchanges newline-delimited JSON with it: UTF-8, one JSON object per line,
  on the helper's standard input and output. Standard error carries logs
  only. The helper serves exactly one app process and exits when its input
  closes.
- Each line from the app is an envelope `{ "as": <principal>, "msg": <JSON-RPC
  request or notification> }`. `as` is `"shell"` for the app itself, or a
  guest instance id that `guest.open` returned on this channel and
  `guest.close` has not closed. Any other value is refused with `forbidden`.
  Owning the helper's standard input is what authenticates the `shell`
  principal ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)).
  `artidir device` starts a helper of its own and owns its input by the
  same rule, so it is the shell of that helper; it calls nothing but
  `devices.*` ([`cli.md` §1](cli.md#1-verbs),
  [decision 54](../docs/decisions.md#54-cores-elsewhere)).
- Each line from the helper is `{ "to": <principal>, "msg": <JSON-RPC response
  or notification> }`, addressed to the principal that made the request or
  holds the subscription.
- If the helper exits unexpectedly, the app restarts it at most
  `HelperRestartMax` times ([`limits.md`](limits.md)). Instance ids do not
  survive a restart: the app calls `guest.open` again for each open guest and
  keeps its frame when the new contract equals the old one, or when the
  guest holds unsaved input ([`bridge.md` §7](bridge.md#7-lifecycle)).
  Subscriptions end with the helper too, and a new helper numbers its own
  from the start again: the app tells each start's subscription ids apart
  and sends an id only to the start that issued it, never to a later one,
  where the same id may name another subscription. What watched subscribes
  again.
- The restarts count over the app's life; a helper that cannot be started at
  all fails at once. When the app quits it closes the helper's input and
  waits up to 5 seconds for it to answer what it already read, then ends it;
  if the app dies, the helper's input closes and it exits too.
- The device listener binds the same channel a second time
  ([§1.2](#12-the-device-listener)).
- The CLI calls the dispatcher in-process.
- The MCP host maps tools to dispatcher calls ([`mcp.md`](mcp.md)).
- A response is always one line of text: a JSON value that carries a file's
  exact text (`arti_read` of a JSON file, or a conflict's current content,
  §5) has each raw line break, which valid JSON admits only as whitespace,
  sent as a space. This holds for results and errors alike.
- A request envelope is one line too. The app writes the params a guest
  sent as their exact text, where a raw line break is JSON whitespace, so it
  sends each raw line feed or carriage return in them as a space: a line
  break left in would end the envelope early and hand the helper the rest
  as envelopes of the guest's own writing, under any principal they name.

### 1.1 A core on another machine

A desktop window may show a core on another machine in place of this one
([decision 54](../docs/decisions.md#54-cores-elsewhere)): the user's own
`ssh` carries the helper channel. What that window keeps to:

- It runs the system's `ssh` in batch mode with one fixed command, which
  runs `artidir core --stdio` there: the same text for every
  destination, since the other machine's shell reads it, and it names
  the folders `artidir` is installed in, since a command `ssh` runs gets
  the system's `PATH` alone. It accepts no host key, keeps no password,
  and forwards no port, agent, display, or credential, whatever the
  user's `ssh` settings say. The destination is one argument after `--`,
  refused when it begins with `-` or holds a space, a control character, or
  one that hides or reorders text.
- Only the user adds a core, in the window, and adding it is the consent;
  its record holds a name and a destination, never a credential. It is
  the window's own, kept on the machine that shows, not the core's:
  neither core knows of the other. The connection is made when a window
  shows that core, and ends with the last one that does.
- The helper ends with the connection. The window then keeps what is not
  saved, and connects again only on the user's word.
- A core the window does not speak is not opened, and the window says
  which version it met.
- A window shows one core and names it in its title. Each core has its
  own `main`, so nothing compares, merges, or links Refs of two, and an
  `artidir://` link opens on the machine it is opened on.
  Consents, bound folders, devices, and agents' grants stay the machine
  state of the core's machine.
- What acts on one machine is off while a window shows another: the
  Finder, the folder picker, keys, the device listener, and what installs
  or connects an agent on it. The window's look stays the user's, kept
  where the window is. A prompt copied for an agent says first which
  machine its Refs are on.

### 1.2 The device listener

The device listener binds the same channel a second time
([decision 40](../docs/decisions.md#40-devices)).
The desktop app starts `artidir core --listen <address>:<port>` in a
process of its own while the user has the listener on, and ends it when
they turn it off or quit; it is never the shell's helper. It ends when
its standard input closes, and the app holds that input and writes
nothing to it, so the listener ends with the app even when the app dies
without quitting. On a machine with no app, `artidir serve` starts it
in the same way, at the port `devices.json` holds while it says the
listener is on, and ends and starts it again at each change of the
record ([`cli.md` §1](cli.md#1-verbs),
[decision 54](../docs/decisions.md#54-cores-elsewhere)). It accepts TCP
connections on a loopback IP address only (`127.0.0.0/8` or `::1`),
takes its sources from machine state, seeds nothing, and makes no
outbound request. What carries a port of the user's private network to
it is the user's to run. A window that shows a carrier's command to copy
says beside it never to use the carrier's public mode, such as
`tailscale funnel`, which puts the port on the internet. Each connection
serves one device and the
guests it opens, with the helper's lines (§1), UTF-8 and one JSON object each:

- They go over TLS, or over the plain connection: one whose first byte
  is `0x16`, a TLS handshake's, is TLS, and any other plain. TLS is 1.3
  alone, ended by the listener itself, with no resumption, no early
  data, and no certificate asked of the device. The listener proves
  itself there with the machine's own P-256 key, kept in `listener.key`
  ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)),
  in a self-signed certificate of which nothing but the key means
  anything. The key's **fingerprint** is the SHA-256 of its public key
  as an uncompressed point (65 bytes), in 64 lowercase hex digits;
  `devices.add` and `devices.renew` return it as `key`, and the pairing
  link carries it ([`cli.md` §5.1](cli.md#51-the-pairing-link)). A
  device that was given a fingerprint MUST send its secret only over
  TLS, once the listener has proved it holds that key, and never falls
  back to the plain connection. The plain one serves a device that was
  given none. A listener whose key cannot be read or made does not
  start.
- Its first line is `{ "secret": "<secret>" }`, within `DeviceHelloMs`,
  TLS's handshake included, and at most `DeviceHelloMaxBytes`. The listener reads `devices.json`
  ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)),
  digests the secret with SHA-256, and compares the digest with every
  device's in constant time. A match while the listener is on
  authenticates that device ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)),
  and nothing is written. Anything else — no match, the listener off, a
  line late, too long, or not that object — is answered with one line,
  `{ "to": "device", "msg": <forbidden error, id null> }`, and the
  connection closes. Each hello is checked as it arrives and answered at
  once, however many failed before it: a refused device learns it at
  once, and nothing is locked out.
- Then `as` is `"device"` for the device itself, or an instance id that
  `guest.open` returned on this connection and `guest.close` has not
  closed. Any other value, `"shell"` and another connection's instance
  among them, is refused with `forbidden`, addressed to `"device"`.
  Replies and notifications are addressed `"device"` or to the instance.
- A connection is bounded: at most `DeviceConnectionsMax` devices are
  served at once, and another that authenticates meanwhile is answered
  `busy`, addressed to `"device"`, and its connection closes; at most
  `DeviceConnectionsMax` connections, counted apart, are saying hello at
  once, and the next waits to be accepted, so connections that never
  authenticate cannot take the places of devices that did; a line longer than
  `DeviceLineMaxBytes` is answered `too_large` and the connection
  closes; a connection on which the device sends nothing for
  `DeviceIdleSecs` closes; the device's requests and its guests' run
  under the deadline of `GuestRequestMaxSecs`, one worker always left to
  the device; and `guest.open` past `DeviceGuestsMax` open guests
  answers `busy`. A device that does not read what it is sent stops
  being read: at most 64 of its requests, and 32 MiB of them, wait to
  run, and at most 32 MiB of lines wait to be written to it, one line or
  request alone larger; past them the listener takes nothing more from
  the connection until they move. A device that takes nothing of a line
  written to it for `GuestRequestMaxSecs`, over TLS not one record of at
  most 16 KiB, cuts the connection.
- A device has one connection: a newer one that authenticates as the
  same device cuts the older, and waits for it to end before it is
  served; another device does not wait for that.
- The listener asks whether the device's record stands as it was when
  the device connected, with the listener on. It reads `devices.json`
  again, when its size, modification time, inode, or change time
  differs from the read before, as each request starts to run and
  before each notification it writes. It also reads it on the
  connection's turns, one in each 100 milliseconds at most: at the
  steps of the requests already running — its own or its guests', so
  between any two files a request works on and before each change — as
  it takes a line and after it writes one, and, while nothing moves on
  the connection, of its own accord; between turns its last reading
  stands. Beside it, it reads `consents.json` and, for a device given
  everything, `sources.json`
  ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)). A turn's look is made by one of them, under the connection's
  lock, while the others go on with the last reading, so it sees a
  change within 100 milliseconds and one look of the record. Once the record changed or is gone, or the
  listener was turned off:
  - nothing the device sent that has not started runs, and nothing
    more is read from it once the listener has seen the change;
  - no notification is written to it, though it sends part of a line,
    as a carrier may;
  - a request already running stops at its first step once the
    listener has seen the change, and is answered `unavailable`
    with `detail: "cancelled"`: what it changed stays changed and
    recorded, and a change in hand is finished;
  - every request that began while the record stood is answered, its
    reply written within `GuestRequestMaxSecs` of the listener's seeing
    the change; what is not written by then never is, and the
    connection is cut, though the system may still deliver what it had
    already taken to send;
  - then the connection ends.

  A request that began was taken up before the listener saw the
  change, so its own deadline, `GuestRequestMaxSecs` from then, has
  passed by the time the bound runs out: the cut drops only replies
  not yet written.

  A device that keeps sending meanwhile may lose a reply: the close
  over what it sent and the listener did not read may reset the stream
  and drop what was not yet sent, as on Linux.

  artidir writes the record by replacing the file, so each of its
  writes gives a new inode and is seen — except where a file system
  gives a freed inode at once to the next file: two writes of the same
  size, in the same tick of the system's clock as the write the
  listener last read, the second given back the inode of the file it
  read, which the first freed, leave the stamp as it was. Neither that
  nor a program that writes the record in place and keeps its size, in
  that same tick, is seen until the record changes again. `serve` also
  reads the whole record each second and compares what it says; a
  change it sees so ends the listener, and every connection with
  it.

  Authority is judged as a request begins and again at its steps, so
  no reply carries what the device could not read when its request
  began ([decision 40](../docs/decisions.md#40-devices)).
- A refusal outside the channel — `forbidden` to a hello, `busy`,
  `too_large` — is one line; then the listener stops writing and reads
  and drops what the device sent, for at most 2 seconds and a MiB,
  until the device closes, so the close does not reset the stream over
  the line. A connection refused at its hello holds its place among the
  hellos meanwhile.
- A connection the device closes answers what it already sent, each
  request still only while its record holds. A connection that is cut —
  replaced, idle, a line not written in time, or replies still owed
  once `GuestRequestMaxSecs` is past — answers nothing more: what it
  sent that has not started never runs, and each request already
  running stops at its next step, since every look at the record
  answers no once the connection is cut. A request cut short delivers
  no account of what it did: what it changed stays changed and
  recorded, and a plan made again shows the rest. So a device that got
  no reply does not know whether its write was made, also when the
  listener itself ended: it reads again before it writes.
- When a connection ends, its guests close and its subscriptions, its
  guests', and their notification queues end, and its capability is
  taken away. Nothing of it resumes: a device that connects again starts
  over, as the app does after a helper restart.

## 2. Versioning

`core.hello` returns `{ "apiVersion": 1, "coreVersion": "<semver>",
"formatVersions": [2], "bridgeVersions": [2], "limits": {…} }`.
Within `apiVersion` 1, changes are additive: new methods, new optional
params, new result fields. Clients MUST ignore unknown result fields. A
result's field is left out only where it names nothing: `file.write` and
`file.create` give a named agent whose write is kept as a proposal
`proposal` in place of `revision`, since no file changed
([`mcp.md` §2](mcp.md#2-grants)); every write gives `revision`.

Called by a `device`, `core.hello` adds `device: { id, name, apps,
documents, documentSources? }`: what its connection was given when it
was minted, never the digest — the apps in `main` whose `data/` it may
write, whether it holds the documents grant in `main`, and the ids of
the mounted sources it holds that grant in, absent while it holds it in
none — so a device learns what it may do before it tries
([`capabilities.md` §3](capabilities.md#3-principals-and-minting)). An
app its record names that is not an app it may write now, and documents
its record allows but that were not minted, in `main` or in a mounted
source, are not among them. The mounted sources it may read are not
there either: `source.list` names them, as it names each caller's.

## 3. Methods

Payloads carry Refs and rels only — never native paths — except
`source.mount` and `source.setMain`, whose `path` comes from the native
picker inside the desktop host.

| Method | Op | Principals | Params → Result |
|---|---|---|---|
| `core.hello` | — | all | `{}` → versions and limits |
| `core.contract` | — | all | `{}` → `{ apiVersion, formatVersions, bridgeVersions, limits, templates, icons, shapes, guide }` |
| `source.list` | `list` | shell, cli, mcp, device | `{}` → `{ sources: [{ id, name, kind, available, overlaps?, machineState? }], workspaceChosen? }`: `workspaceChosen`, where the sources come from machine state, says whether a workspace folder was chosen; `overlaps`, the id of the earlier source whose folder a source's is, is inside, or is around, which keeps it unavailable, given only to a caller this list shows that source to; `machineState`, `true` where a source's folder is, is inside, or is around machine state, which keeps it unavailable ([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)) |
| `source.mount` | `mount` | shell | `{ path }` → `{ source }` |
| `source.unmount` | `mount` | shell | `{ id }` → `{}` |
| `source.setMain` | `mount` | shell | `{ path? }` → `{ source }`: choose the workspace folder ([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)) — the folder the picker returned, or without `path` the default folder, made if absent — and seed it ([`refs-and-storage.md` §7](refs-and-storage.md#7-seeding)); `unsupported` where the host gave the sources instead of machine state |
| `catalog.list` | `list` | all | `{ ref, cursor?, limit? }` → `{ entries: [Entry], cursor? , truncated }` |
| `catalog.apps` | `list` | shell, device | `{}` → `{ entries: [Entry], truncated }` |
| `catalog.agents` | `read` | shell, cli, mcp, device | `{}` → `{ agents: [AgentState], truncated }`: every agent card the caller may read, with what the disk shows of what it fills |
| `catalog.search` | `list` | shell, mcp, device | `{ query, limit?, content? }` → `{ results: [Entry & { score, match, snippet?, line? }], truncated }` |
| `catalog.waiting` | `read` | shell, device | `{}` → `{ apps: [WaitingApp], truncated }`: what waits for the user in each app of `main:apps` whose valid manifest names a waiting file the caller may read |
| `artifact.inspect` | `read` | all | `{ ref }` → `{ ref, kind, manifest, contract?, agents?, size?, modified? }` |
| `artifact.reveal` | `read` | shell | `{ ref, app? }` → `{}`: the system shows the file or folder — selected in the Finder, or opened in the application whose bundle identifier `app` names; `unsupported` where the host has no system to ask |
| `file.read` | `read` | all | `{ ref, encoding?, download? }` → `{ ref, revision, size, encoding, content, proposal?, stale? }`: with `download`, for a file the user opened, one not on this machine is brought first ([`refs-and-storage.md` §3](refs-and-storage.md#3-secure-resolution)); to a named agent, its own proposal for the file in place of the disk, with `proposal` and `stale` ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) |
| `file.write` | `write`, or `propose` of it, or of the create a caller's own proposal makes | shell, guest*, cli, mcp, device | `{ ref, content, encoding?, baseRevision }` → `{ ref, revision }`, or `{ ref, proposal }` for a named agent that may only propose it, the file unchanged ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) |
| `file.create` | `create`, or `propose` of it | shell, guest*, cli, mcp, device | `{ ref, content, encoding? }` → `{ ref, revision }`, or `{ ref, proposal }` as `file.write` |
| `file.delete` | `delete`, or `propose` of it, or of the create a caller's own proposal makes | shell, guest*, cli, mcp | `{ ref, baseRevision }` → `{}` ([`refs-and-storage.md` §5.5](refs-and-storage.md#55-delete)), or `{ proposal }` as `file.write`; `{}` too for a delete that withdraws the caller's own proposal to create the file |
| `app.create` | `create` | shell, mcp | `{ name, files?, template? \| from? }` → `{ ref, issues }`: a new app folder under `main:apps/`; `from` makes a lone page an app |
| `app.entry` | `read` | shell, mcp | `{ ref }` (an app) → `{ html, ref, revision }`: the entry with the guest client placed, and the storage and database layers for an entry that uses them, for MCP Apps resources; records the entry in history (`seen`) |
| `app.state` | `read` | shell, mcp, device | `{ ref, at? }` (an app) → InitialState ([`bridge.md` §2](bridge.md#2-handshake)): its `data/` files, at most `ListPageMax`, with revisions and states and no content; `writable` is what this caller may save, or propose, under the app's contract and its own grants. With `at`, the shell's and a device's alone, the InitialState of a guest of the past at that moment: nothing writable ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `waiting.answer` | `create` | shell, device | `{ app, item, digest }` and one of `allow`, `choice`, or `text` → `{ ref, revision }`: the outbox file that answers the item at that digest, created as `file.create` creates it |
| `waiting.prune` | `delete` | shell, device | `{ app }` → `{ removed }`: each answer in the app's outbox whose receipt is settled, deleted as `file.delete` deletes |
| `inbox.send` | `create` | shell, device | `{ to, text }` → `{ ref, revision }`: the text, word for word, in a new file of the folder the app `to` takes text in, created as `file.create` creates it ([decision 52](../docs/decisions.md#52-sending-between-apps)) |
| `history.list` | `read` | shell, device | `{ ref?, limit?, run?, by?, app?, since?, until? }` → `{ entries: [{ at, ref, op, principal, by?, run?, proposed?, app?, before?, after?, available }] }` (`by`: the name the writer declared or was started `--as`, or the name the user gave the device that wrote; `run`: the run the write named; `proposed`: for a write that accepted a proposal, the agent whose it was, whose name `by` selects it by too; `app`: the app whose page made the write outside its own folder, where the caller may read that app; `run`, `by`, `app`, `since`, and `until` narrow what it lists, [`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `history.read` | `read` | shell, device | `{ ref, revision, encoding? }` → `{ ref, revision, size, encoding, content }`: the bytes history kept of that revision of the file, as `file.read` gives a file ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `history.plan` | `read` | shell, device | `{ run }`, `{ by, since, until? }`, or `{ app, since, until? }`, with `refs?` → `{ files: [{ ref, state, before?, after?, current?, error? }], truncated }`: what an undo of the selection would do to each file it wrote, to `HistoryUndoMaxFiles` files, changing nothing ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `history.restore` | `write` | shell, device | `{ ref, revision, baseRevision? }` → `{ ref, revision }`: a device's judged as its own `file.write`, or `file.create` when the file is gone, would be ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `history.undo` | `write` | shell, device | as `history.plan` → `{ run, files: [{ ref, state, revision?, error? }] }`: each file put back by its own guarded write, as a run of its own; `too_large` past `HistoryUndoMaxFiles` files; each file judged under the caller's own capability, a device removing only what a run it selects made in the `data/` of an app it may write ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `proposals.list` | `read` | shell, device | `{ agent?, app? }` → `{ proposals: [{ id, agent, ref, app?, op, at, base?, revision?, size?, run?, state }], truncated, unreadable?: [{ id, agent }] }`: what named agents propose for files the caller may read, at or under `app`, newest first, to `ListPageMax`; each one's `app` is the app the grant it was made under was minted for, which an accept judges it by, where the caller may list that folder, and absent for a create-only folder's; `state` is `waiting`, or `stale` when the file is no longer at `base`; `unreadable`, for the shell, the records that cannot be read, which `proposals.reject` removes ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) |
| `proposals.read` | `read` | shell, device | `{ id, encoding? }` → `{ id, ref, app?, size, encoding, content }`: the bytes a proposal would write, as `file.read` gives a file, empty for a delete; `not_found` for an id no proposal the caller may read has |
| `proposals.accept` | the proposal's: `write`, `create`, or `delete` | shell, device | `{ ids }` → `{ proposals: [{ id, state, revision?, error? }] }`: each written as the caller's own write, one file at a time; `state` is `accepted`, `stale` with `detail` `changed` or `level`, `refused` with `error` the refusal's `data`, or `gone` ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) |
| `proposals.reject` | `write` | shell, device | `{ ids }` → `{}`: the proposals dropped, each for a file the caller may write; `forbidden`, dropping none, when it may not write one |
| `diagnostics.report` | — | guest* | `{ level, message, source?, line? }` → `{}` (the desktop host forwards the guest's `notifications/artidir/log`; in an MCP Apps host the `arti_log` tool records the same entry through `tool.call`) |
| `diagnostics.list` | `read` | shell, cli, mcp | `{ ref, limit? }` (an app, or an `.html` file) → `{ entries: [{ at, level, message, source?, line? }] }` |
| `watch.subscribe` | `watch` | shell, guest*, mcp, device | `{ refs: [Ref] }` (of one source) or `{ dir: Ref }` → `{ subscription, generation }`: what the Refs resolve to must be the caller's to watch too; a file may not exist yet when its folder does; `watch_limit` past `WatchMaxPaths` ([`events.md`](events.md)) |
| `watch.unsubscribe` | — | shell, guest*, mcp, device | `{ subscription }` → `{}`; an id the caller does not hold changes nothing |
| `tool.call` | per tool | guest*, mcp | `{ name, arguments }` → the tool's `structuredContent` ([`bridge.md` §4](bridge.md#4-tools)); `arti_send`, the desktop host's to send, is `unsupported`, to a guest and to `mcp` alike |
| `guest.open` | `read` | shell, device | `{ ref, at? }` (an app, or an `.html` file) → `{ instance, entry: { html, ref, revision }, contract, past? }`; records the entry in history (`seen`). With `at`, a second already ended, it opens a guest of the past, gives `past: { at, reach }`, and records nothing ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `guest.close` | — | shell, device | `{ instance }` → `{}` |
| `guest.folder` | — | shell | `{ instance, folder, file }` (a request of the instance's app, a rel below the folder bound to it) → `{ ref }`: the file's Ref, from the folder the instance holds for that request now; `forbidden`, with no Ref, when the instance is not open or holds no folder for it, and with `detail: "past"` for a guest of the past. The desktop host asks it after a guest's folder-form `arti_open` ([`bridge.md` §4](bridge.md#4-tools)), whose answer carries no Ref |
| `guest.key` | — | shell | `{ instance, name }` (a key request of the instance's app) → `{ key, host, app }`: the user's name for the key bound to that request and the host it is bound to, for the desktop host to start `artidir-keys send` with after the guest's `arti_send` ([`bridge.md` §4](bridge.md#4-tools)); `app` is the app's Ref, for `--for`. The core reads the app's contract again for it, and answers only while the instance is open, the desktop shell opened it, its page came from the folder now at its app's Ref, the user's consent to the app's exact list of hosts holds, a key is bound to the request for that folder at the host the manifest names for it now, and that host is one the instance may reach. Anything else, a contract that cannot be read now included, is `forbidden`, with no Ref ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)); for a guest of the past, `forbidden` with `detail: "past"`, before anything is read ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) |
| `consent.grant` | `mount` | shell | `{ ref }` (an app) → `{ contract }` |
| `consent.revoke` | `mount` | shell | `{ ref }` → `{ contract? }` (absent when no app's contract can be read at `ref` now) |
| `consent.bind` | `mount` | shell | `{ ref, name, folder, write? }` (an app, a request of its manifest, a folder, and the user's answer to a request that asks to write there) → `{ contract }` |
| `consent.unbind` | `mount` | shell | `{ ref, name }` → `{ contract? }` (absent when no app's contract can be read at `ref` now) |
| `consent.bindDatabase` | `mount` | shell | `{ ref, name, file }` (an app, a database request of its manifest that names no file of the app's own, a SQLite file) → `{ contract }` |
| `consent.unbindDatabase` | `mount` | shell | `{ ref, name }` → `{ contract? }` (absent when no app's contract can be read at `ref` now) |
| `consent.bindKey` | `mount` | shell | `{ ref, name, key }` (an app, a key request of its manifest, the user's name for a key `artidir-keys` keeps) → `{ contract }` |
| `consent.unbindKey` | `mount` | shell | `{ ref, name }` → `{ contract? }` (absent when no app's contract can be read at `ref` now) |
| `consent.catalog` | `mount` | shell | `{ ref, name, granted }` (an app, a list of its manifest's `catalog`, whether the user gives it) → `{ contract? }` (absent when it takes a list back and no app's contract can be read at `ref` now) |
| `prefs.get` | `prefs` | shell | `{}` → `{ preferences, revision?, advisory? }` |
| `prefs.set` | `prefs` | shell | `{ patch, baseRevision? }` → `{ preferences, revision }` |
| `access.get` | `prefs` | shell | `{}` → `{ access, revision?, missing? }`: what agents may reach and do, `agents.json`; `missing`, the Refs of entries that name nothing now, no folder there for an app entry, nothing for a folder entry, or no source of the id mounted, each once, in order ([`mcp.md` §2](mcp.md#2-grants)) |
| `access.set` | `prefs` | shell | `{ access, baseRevision? }` → `{ access, revision }`; a set new to its name begins with no proposals, and a set removed takes its own with it ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) |
| `state.get` | `prefs` | shell | `{}` → `{ state, revision? }`: the shell's state in `state.json` — the pinned apps, the recents, when each app was seen, what was used on each day, and the rail's layout ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)) |
| `state.set` | `prefs` | shell | `{ state, baseRevision? }` → `{ state, revision }` |
| `devices.get` | `prefs` | shell | `{}` → `{ devices, revision? }`: the devices the user added, without any digest, and whether the device listener is on and its port, `devices.json` ([decision 40](../docs/decisions.md#40-devices)) |
| `devices.add` | `prefs` | shell | `{ name, everything? }` → `{ devices, id, secret, key?, revision }`: a device with a new id and a new secret, returned this once with the fingerprint of the key the device listener proves the machine with (§1), holding everything a device may be given or nothing but `main` to read |
| `devices.renew` | `prefs` | shell | `{ id }` → `{ devices, id, secret, key?, revision }`: a new secret for the device `id`, returned this once, its id, name, apps, documents, sources, and those for documents kept |
| `devices.set` | `prefs` | shell | `{ devices, baseRevision? }` → `{ devices, revision }`: the listener on or off, its port, and each device by id — renamed, its apps, documents, sources, and those it writes documents in changed, or removed |

### Callers and tools

`all` includes `device`. A `device` gets only the methods that name it;
its guests are `guest` principals, which the device's own connection
forwards ([decision 40](../docs/decisions.md#40-devices)).
A `guest.close` from a device closes only an instance opened on its own
connection.

`guest*`: guests never call the core API directly. The desktop host forwards
a guest's `tools/call` as `tool.call` under that instance's principal, and
subscribes to its watched files under the same principal. The MCP host maps
its tools to `tool.call` and the other methods under the `mcp` principal
([`bridge.md` §4](bridge.md#4-tools)).

`tool.call` takes the arguments of [`bridge.md` §4](bridge.md#4-tools); for
the `mcp` principal it also takes the `{ ref, … }` forms and the
`arti_inspect`, `arti_check`, and `arti_update_app` tools of
[`mcp.md` §3](mcp.md#3-tools), and refuses `arti_waiting` and
`arti_query`, a guest's
alone, with `unsupported`. It has no fixed op:
it checks the op that the tool's table names, for every Ref the tool
touches, before the tool runs. For the `mcp` principal, `arti_read` content
is capped by `MCPReadMaxBytes`.

The core opens no database and starts no program: for `arti_query` it
finds the file and asks its host, `artidir core`, which starts
`artidir-query` beside it with the file's path on its standard input
([`query/README.md`](../query/README.md)). The path goes to that program
alone, and into no answer, error, or log. Where the host has no such
program the tool is `unsupported`.

A guest of the past, one `guest.open` opened with `at`, calls
`core.hello`, `core.contract`, `watch.unsubscribe`, and `tool.call` with
`arti_read`, `arti_read_many`, and `arti_list`, which read the past. Every
other method is refused with `forbidden`, `detail: "past"`, before its
params are judged, and so is every other tool, by the `name` of its
`tool.call`, before its arguments are
([`refs-and-storage.md` §8](refs-and-storage.md#8-history)).

### Showing an artifact outside artidir

`artifact.reveal` lets the desktop host show an artifact outside artidir —
Reveal in Finder, or another app named by `app` — while the folder's
native path stays in the helper: it opens `ref` as any read does,
after in-root symlinks, and asks the system to show what it opened (on
macOS `open -R`, or `open -b <app>`). The reply is empty, so no native path
crosses the channel. `app` is a bundle identifier: letters, digits, `.`,
and `-`. A core its host gave no system to ask, and a system that cannot
show it, answer `unsupported`.

### Sources

`source.mount` adds the folder at `path`, which the desktop's folder picker
returned, as a mounted source named after it
([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)); a folder that is
already a source's, by whatever path reaches it, answers that source, and
the workspace folder answers `main`. Both `source.mount` and
`source.setMain` refuse a folder that overlaps a source or machine state,
or may, by the rules of that section (`forbidden`, with `overlap`,
`machine_state`, or `overlap_unknown`: [§5](#5-errors)). A refusal changes no record,
though the table may have been built again, which may end a source's
guests as any new table does. `source.unmount` removes a mounted source:
its guests end, and the
records keyed by its Refs are cleared as `source.setMain` clears `main:`
records, so a folder mounted later under the same id inherits no grant,
consent, bound folder, pin, time an app was seen, or place in the rail's
layout; a group left with none of its apps goes too. A guest still open
loses its grants on that source at once. A device that was given the
source by name loses it first, in `devices.json`, and when that cannot be read or
written the source stays; `source.mount` clears an id it just took from
any device's record that still names it, and does not mount when it
cannot. The workspace cannot be unmounted (`forbidden`); an id no
source has is `not_found`. Where the host gave the sources instead of
machine state, `source.mount`, `source.unmount`, and `source.setMain` answer
`unsupported`.

### Devices

`devices.get`, `devices.add`, `devices.renew`, and `devices.set` manage
`devices.json`
([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)),
and never show or take a digest. `devices.get` reads a file that breaks
a rule as no device and the listener off, with its revision; of a
device's sources it shows those a device may be given now, so an id that
names no mounted source is never sent back; of those its record names
for documents, it shows each that is shown among its sources and that
does not touch the workspace, so what `devices.set` refuses is never
sent back either.
`devices.add` makes the device's id and its secret — 32 bytes from the
system's random source, as 64 lowercase hex digits — keeps the secret's
digest, and returns the secret this once, with `key`, the fingerprint of
the key the device listener proves the machine with (§1), where the host
runs a listener, as `artidir core --stdio` does; a key that cannot be read
or made adds nothing (`internal`), since a link without one would have the
device trust whatever answers. It refuses a name that is
empty, longer than `WriterNameMaxBytes`, or holds a character of the
narrow set a device's name is refused by
([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state);
the name is shown by the rule of [`cli.md` §2](cli.md#2-reports)), or
that history would keep as nothing or whose key (§8 of
[`refs-and-storage.md`](refs-and-storage.md#8-history)) another
device's name has
([decision 40](../docs/decisions.md#40-devices))
(`invalid_params`), a device past
`DevicesMax` (`too_large`), and a file that breaks a rule, which it
leaves as it is (`unsupported`). `devices.renew` makes a new secret for
the device it names, the same way, keeps its digest in place of the old
one, so the old secret reaches no one, and returns it this once, with
`key` as `devices.add` does; the device's id, name, apps, documents, and sources, those for documents
among them, and every other device, stay. It
refuses an id the file does not hold (`invalid_params`) and a file that
breaks a rule, which it leaves as it is (`unsupported`), and writes as
`devices.add` does, guarded by the revision it read. `devices.set`
replaces the file as `access.set` does, guarded by its revision: it keeps each device it
names by id with that device's digest, renamed, with its apps — Refs in
`main` — its documents, and its sources — ids of sources mounted now,
never `main` and never one that touches machine state
([`capabilities.md` §3](capabilities.md#3-principals-and-minting)) — and
removes the others; an id the file does not hold is refused
(`invalid_params`), so it never adds a device or changes a digest, and so
is a name it changes to one `devices.add` would refuse, judged against
the file it asks for (so two devices may trade names), and so
is a source that is none of those, at its place in `sources`. A device's
`documentSources` are, of its `sources` in the same call, the ids of
those it may write documents in; refused the same way, at its place in
`documentSources`, are an id that is not among them, so a folder taken
from a device takes its documents with it; a source that touches the
workspace — is the workspace folder, lies in it, or holds it where a
Ref reaches; and, when the device did not hold documents in it before,
a source whose documents grant would not be minted now — a walk does
not see it whole, or its own folder is an app's or an agent's
([`capabilities.md` §3](capabilities.md#3-principals-and-minting)). It writes
`reach` as named, or none. Each change to a device's record ends that device's
connection; the desktop host starts the listener again after each
`devices.set` and `devices.renew`, which ends every device's connection,
and each connects again under what it now holds
([decision 40](../docs/decisions.md#40-devices)).

### Preferences, grants, and the shell's state

`prefs.get`, `access.get`, `state.get`, and `devices.get` leave out
`revision` while their file is not there. The `set` that makes the file sends
no `baseRevision`, or `null`; any other names the revision it read, and a
`set` that names none where the file is there, or one where it is not, is a
`conflict`.

`state.get` and `state.set` read and replace the shell's `state.json` as
`access.get` and `access.set` do `agents.json`: digest-guarded, a file that
does not parse read as empty with its revision, and replaced only by a
`state.set` that names that revision. `state.get` leaves out an entry that is
not a Ref by its grammar; a Ref in a source that is not configured stays, so
a pin outlives an unplugged volume. `state.set` refuses an entry that is not
a Ref (`invalid_ref`) and more than `PinsMax` pins or `RecentsMax` recents
(`too_large`).

The `days` of use are calendar days, newest first, each once: `state.set`
refuses a `day` that is not one, written `2026-11-12`, or is not older than
the day before it, a day that holds nothing, and a Ref a day already holds
(`invalid_params`, at the day or the member); a Ref that is not one
(`invalid_ref`); and more than `DaysMax` days or `DayUsedMax` Refs in a day
(`too_large`). `state.get` leaves out a day that is not one or is not older
than the day kept before it, and from each day a Ref that is not one or
was held before, with a day left holding nothing.

The rail's `layout` places each app once and names each group once:
`state.set` refuses an entry that is neither `{ ref }` alone nor
`{ group, apps }` without `ref`, a group whose name is only spaces or that
holds no app, a group named as one before it, and an app placed before
(`invalid_params`, at the entry or member); more than `LayoutGroupsMax`
groups, `LayoutAppsMax` apps in all, or a name longer than
`GroupNameMaxBytes` (`too_large`). `state.get` leaves out, entry by
entry, an entry of neither shape, an app that is not a Ref or was placed
before, a group named before or with a name `state.set` refuses, and a
group left with none of its apps. The shell shows each app where the layout places it and the
rail's other apps after them, in the rail's order; an app the layout
places that the rail does not hold is not shown, so an app on an unplugged
volume keeps its place.

### An app's entry, and what an author reads

`app.entry` returns an app's entry as a view in an MCP Apps host must receive
it: the entry file's bytes with the guest client placed by the rule of
[`rendering.md` §2](rendering.md#2-host-injections), and no CSP or tokens,
which that host provides. `ref` and `revision` name the entry file itself.
Into an entry that names `download`, `guest.open` places the download layer
too, and into one that names `database`, both place the database layer,
last.
For an entry that names `localStorage` or `sessionStorage`, `app.entry` and
`guest.open` place the storage layer after the client, composed with the
key files of the app's `data/storage/`
([`format.md` §3.7](format.md#37-web-storage)) that the caller may read —
and, for `guest.open`, that the instance may read too — each as its rel,
exact text, revision, and time of last change, up to `StorageMaxBytes`
for `guest.open` and `MCPReadMaxBytes` for `app.entry`. A folder that cannot be
listed, that a link takes elsewhere, or that holds a key file the reader
may not read gives a store composed as unread, which saves nothing; a lone
page's is composed as a page's. Neither fails the call; only a request
stopped does. A guest of the past's store is composed with the key files
of its moment: one whose value history no longer holds is left out, and
the store says it is not whole (`truncated`).

`core.contract` returns what an author needs before writing an app
([decision 24](../docs/decisions.md#24-agents-change-apps)): the versions and
limits of `core.hello`, the embedded `templates`, the portable `icons`
([`format.md` §3](format.md#3-manifest-optional)), the `shapes` an icon may
be drawn in ([`format.md` §3.4](format.md#34-the-tile)), and `guide`, a
short Markdown text. What every app needs comes first — the three rules of an
app, the client API ([`bridge.md` §8](bridge.md#8-the-guest-client)), the
manifest, what fails in the sandbox, and checking — then a section for each
thing only some apps do, and the card of an agent that fills an app
([`format.md` §3.1](format.md#31-agent-cards)). `artidir contract` prints
it, by its sections or whole ([`cli.md` §1](cli.md#1-verbs)); the MCP tool
`arti_contract` returns it.

### Creating an app

`app.create` builds the new folder in a staging directory and publishes it
with a no-replace rename under `main:apps/<slug>`, where the slug comes from
`name` (`[a-z0-9-]`, at most 48 bytes) and gets the suffix `-2`, `-3`, … when taken;
it never replaces anything. `template` names an embedded template
([`cli.md` §1](cli.md#1-verbs)); `files` is a list of `{ file, text | base64 }`
with rels inside the new folder, added after the template's files and
replacing any of the same name in any spelling — at most `CreateAppMaxFiles`
files and `CreateAppMaxBytes` in total, including `app.html`. Two of
`files` whose names a filesystem may take for one, such as `Notes.md` and
`notes.md`, are `invalid_params` at the second, before anything is made. `files` may not contain
`arti.json`: the core writes the manifest itself — the template's, written
like a JSON value from a tool with `name` replaced, or
`{ "arti": 2, "name": <name> }` without a template. A template's
README's first heading and its page's `<title>` and `<h1 id="title">`
say `name` too, as `scaffold`'s do. `from` makes a lone
page an app
([decision 55](../docs/decisions.md#55-web-storage)):
the Ref of an `.html` file, read as the caller reads a file — `read` on it
and on what it resolves to, checked before anything is read, as for a Ref
the schema types, which `from` is not, since the method's op is `create` —
at most `CreateAppMaxBytes`, whose bytes become the new app's `app.html`.
The page stays where it is. `from` with `template` is `invalid_params`
at `/from`, and so is an `app.html` among `files` beside it. The
result carries the new app's `check` issues. An app created by the `mcp`
principal joins its grants at once as visible, editable, and changeable, and
is recorded in `agents.json` only when the grants came from that file
([`mcp.md` §2](mcp.md#2-grants))
([decision 20](../docs/decisions.md#20-agent-workflow),
[decision 24](../docs/decisions.md#24-agents-change-apps)). A request that is
stopped stops before the folder is published, where no app is made, or not
at all: once the folder is published, the app joins those grants and is
recorded, its issues are read, and the request is answered
([`refs-and-storage.md` §5](refs-and-storage.md#5-writes)).

### Listings and search

`Entry`:

```jsonc
{
  "ref": "main:apps/tasks",
  "name": "Tasks",               // manifest name or file name
  "kind": "app",                 // file | folder | app
  "fileKind": null,              // for files: markdown | html | image | json | text | pdf | other
  "size": 1843,                  // files only
  "modified": "2026-09-27T08:12:03Z",
  "manifest": { "state": "valid", "icon": "kanban", "accent": "#3f4fd8", "issues": [] },
  "tile": {                      // catalog.apps only, for an app whose manifest holds `tile`
    "ref": "main:apps/tasks/data/status.json", // the file it names, to watch
    "line": "3 cards are due",   // absent when the file gives none
    "count": 3,                  // absent when the file gives none
    "shape": "rings",            // how its icon is drawn without a drawing, with its values; both absent when it names none
    "values": [{ "value": 0.6 }, { "value": 0.2, "new": true }, {}] // {} is a place kept for what has not come yet
  },
  "drawing": [                   // catalog.apps only, for an app whose valid manifest holds a drawing
    { "d": "M 64 45 L 64 29", "line": 10, "light": "lit", "strength": 0.61 }, // line absent when filled, strength when wholly lit
    { "d": "M 36 86 C 36 70.54 48.54 58 64 58 C 79.46 58 92 70.54 92 86 Z", "light": "amber" } // lit | amber | cut | clear
  ],
  "inbox": {                     // catalog.apps only, for an app whose valid manifest names an inbox
    "ref": "main:apps/tasks/data/inbox", // the folder, below the app as listed
    "desc": "A card to add",     // absent when the manifest gives none
    "maySend": true              // whether this caller may send there now
  }
}
```

A source's `name` is its root folder's name; its path stays in the core.
`catalog.list` returns one folder's entries in name order (bytes), a page
of at most `limit` (default and cap `ListPageMax`) at a time; `cursor`
resumes after the last entry of a page and is absent on the last page, and
`truncated` says the folder had more than `ScanMaxEntries` entries. Hidden
entries, names a Ref cannot hold, symlinks that leave the root, special
files, and entries the caller may not list are left out. A symlink shows
the kind, size, and time of what it reaches, so it is listed only when the
caller may list both the link and what it reaches. `history.list`
returns 100 entries unless `limit` says otherwise.

`catalog.apps` returns the apps directly inside `main:apps/`, where
templates and agents create them, at most `ListPageMax`
([decision 28](../docs/decisions.md#28-the-window)). It reads that one
folder on each call, so it needs no scan. The shell adds the apps the user
pinned from other places (machine state) and keeps a directory subscription
on `main:apps` ([`events.md` §4](events.md#4-consumers)), so an app an agent
creates in a terminal appears at once. Apps elsewhere are found in the
library and by search.

For an app whose valid manifest holds `tile`
([`format.md` §3.4](format.md#34-the-tile)), `catalog.apps` gives `tile`:
the Ref of the file the manifest names, as listed, and the line and the
count that file holds now, each absent when the file gives none; and its
`shape` with the `values` it is drawn with, as many as the shape draws and
each within what it draws, both absent when it names no shape. It reads
the file on each call, up to `TileFileMaxBytes`, and only what resolves
inside the app folder. A caller that may not read the file gets no `tile`:
a line is content, so the listing shows no more than a read would. The
line is untrusted text. No other method gives a tile; a window keeps the
line and the icon current by watching the file ([`events.md` §4](events.md#4-consumers)).

For an app whose valid manifest holds a drawing
([`format.md` §3.10](format.md#310-the-drawing)), `catalog.apps` gives
`drawing`: its parts in the order they are drawn, each lit as the values of
the app's tile light it now, or as it was drawn where the tile gives none
or the caller may not read its file. A path holds `M`, `L`, `C`, and `Z`
alone, absolute, a space between any two, each number to a hundredth, so a
window draws it without reading SVG. No other method gives a drawing.

For an app whose valid manifest names an inbox
([`format.md` §3.8](format.md#38-what-an-app-takes)), `catalog.apps`
gives `inbox`: the Ref of the folder, below the app as listed; `desc`,
what the app takes, on one line as a tile's line is shown (each run of
white space and control characters one space, at most 200 characters),
absent when the manifest gives none or nothing of it is left; and
`maySend`, whether this caller may send there now: the checks `inbox.send`
makes before it writes, judged for a file in that folder. A caller that
may not read the app, as listed and as it resolves, gets no `inbox`. The
`desc` is untrusted text. Reading `inbox` sends nothing and grants
nothing.

`catalog.search` matches names, manifest text, and tags from the in-memory
index. With `content: true` it also scans the contents of Markdown, text,
and JSON files on demand — at most `ContentSearchMaxFiles` files of at most
`ContentSearchMaxFileBytes` each, most recently modified first — and sets
`truncated` when it stops early. `match` is `name` or `content`; a content
match carries a `snippet` (untrusted text, at most 160 bytes) and its `line`.
Query and text are compared **folded**: Unicode case folding, NFD, combining
marks and tatweel removed, then ة→ه, ى→ي, ی→ي, ٱ→ا — so `احمد` finds `أحمد`
and `cafe` finds `café`. There is no persistent index. `score` is 1 for a
name equal to the query, 0.8 for a name that starts with it, 0.6 for a
name that contains it, 0.4 for a manifest name, description, or tag that
contains it, and 0.3 for a content match; results come best first, then by
Ref, one per Ref (a name match wins). Content is scanned only in files the
caller may read as well as list.

`modified` is the file's own modification time. A folder's time is its
manifest's time if it has one, else the directory's. A data file's "last
written" is never borrowed from its folder. `artifact.inspect` gives an
artifact's `size` (files only) and `modified` by the same rules, so the
inspector need not list a folder to learn them.

`manifest.state` is `valid`, `absent`, or `ignored`. `artifact.inspect`'s
`manifest.normalized` is a valid manifest as the core reads it: defaults
applied (an app's `entry`), unknown and inert fields left out (`sort` and
`agent` on an app; every app field on a folder: `entry`, `schemas`,
`network`, `folders`, `databases`, `tile`, `drawing`, `outbox`, `waiting`,
`inbox`, `catalog`, and `keys`), an unknown icon
or an accent that is not a color dropped and an accent in lowercase,
`schemas` as an ordered list of `{ match, schema }`, an app's `folders`,
when it asks for any, as a list of `{ name, desc?, suggest?, write? }` in
name order, with `write` only when it is `true`, its `databases`, when it
asks for any, as a list of `{ name, desc?, file }` for one of its own and
`{ name, desc?, suggest? }` for one the user chooses, in name order, its
`tile` as `{ file, line, count, shape?, values? }`, with
`/line`, `/count`, and `/values` for a pointer it does not name, `shape`
only for one this format knows, and `values` only with a shape or a drawing
that a value lights, its `drawing`, when it can be drawn, as a list of
`{ d, line?, light, value? }` with each path as `catalog.apps` gives it,
its `outbox` as `{ folder, receipts? }`,
its `waiting` as `{ file, answers? }`, with `answers` only when it is
`"window"`, its `inbox` as `{ folder, ext, desc? }`, with `txt` for an
`ext` it does not name, each of their files and folders a path relative
to `data/`, its `catalog`, when it asks for a list this format knows, as
an object of those lists alone, each `{ desc? }` under its name, its
`keys`, when it asks for any, as a list of `{ name, host, desc? }` in name
order, and a folder's `agent` with `uses` defaulting to `[]`
([`format.md` §3.1, §3.3, §3.4, §3.5, §3.6, §3.8, §3.9, §3.10, §3.11, §7](format.md#7-validation)).

`agents` (apps only) lists the agent folders whose card fills the app: a
Ref in the card's `fills` is the app's folder or lies within it, compared
whole segment by segment, byte for byte, with the app's Ref as given and as
resolved. It holds the cards the caller may list and read, from the index
`catalog.search` keeps and as fresh as it is, sorted by Ref, at most
`ListPageMax`. Each is `{ ref, name, fills, expect?, where?, runner?, uses }`,
with `fills` narrowed to the Refs within this app. A card grants nothing:
its text is untrusted, and its `fills` reach nothing
([`format.md` §3.1](format.md#31-agent-cards)).

### Agents

`catalog.agents` returns every card the caller may list and read, found as
`artifact.inspect` finds them, sorted by Ref, at most `ListPageMax`;
`truncated` says there were more, or the index stopped early. It reads only
what the disk shows and runs nothing
([decision 33](../docs/decisions.md#33-agents-and-their-cards)).
`AgentState`:

```jsonc
{
  "ref": "main:agents/importer",   // the agent folder
  "name": "Bank import",           // as in Entry
  "desc": "Imports the bank's monthly export", "icon": "money", "accent": "#15803d",
  "expect": "P31D", "where": "this-mac", "runner": "launchd script", "uses": ["Gmail"],
  "state": "late",                 // invalid_data | failed | not_seen | on_request | on_time | late
  "lastWrite": "2026-09-01T07:02:00Z",
  "fills": [
    {
      "ref": "main:apps/budget/data/inbox",   // as the card names it
      "readable": true,
      "app": "main:apps/budget",              // the innermost app that is or holds it
      "file": "main:apps/budget/data/inbox/2026-09.csv",
      "modified": "2026-09-01T07:02:00Z",
      "data": "valid",                        // a data file's state, as in bridge results
      "expect": "P31D",                       // the fill's own expectation, or the card's
      "late": true,                           // its file is older than that expectation
      "writer": "mcp"                         // shell | guest | cli | mcp | device, when history knows
    }
  ],
  "runs": [                                   // its newest run records, newest first
    {
      "ref": "main:agents/importer/runs/20260901T070100Z.json",
      "valid": true,
      "start": "2026-09-01T10:01:00+03:00", "end": "2026-09-01T10:02:00+03:00",
      "outcome": "failed",                    // ok | failed | interrupted
      "job": "import", "note": "The bank's export was empty"
    }
  ]
}
```

- `desc`, `icon`, and `accent` are the card's manifest's, as `Entry` gives
  `icon` and `accent` ([`format.md` §3](format.md#3-manifest-optional)): an
  icon the format does not name and an accent it does not accept are left
  out, and each is absent when the manifest has none. They are untrusted
  display text that decorates the card and grants nothing; like the rest of
  a card's text, they never enter a prompt the shell writes
  ([decision 33](../docs/decisions.md#33-agents-and-their-cards)).
- A fill is `readable` when the caller may read its Ref; an unreadable fill
  carries nothing more, so a card reveals nothing its reader may not read.
- `file` is the fill itself when it is a regular file, or the most recently
  modified regular file below it when it is a folder — at most
  `ScanMaxEntries` entries and `ScanMaxDepth` folders deep, never through a
  symlink, and `truncated` is set when the walk stopped early. Without a
  file there, the fill has no `file`. It is `absent` when nothing is at its
  Ref nor at the folder that would hold it, as when its app was deleted or
  moved: nothing can be written there without making that folder first,
  which `put` never does. A fill whose file is not written yet, in a folder
  that exists, is not absent, and a caller that may not read that folder
  is not told. `modified` is that file's own
  modification time (§3, `Entry`): for a file that arrived through a sync
  tool, the time it arrived.
- `data` is that file's state as in bridge results: a `.json` file that is
  not JSON is `invalid_json`, one that fails the schema its app maps to it,
  or the shape its app's manifest names for it
  ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)),
  is `schema_mismatch`.
- `writer` is the principal kind of the newest write the activity log holds
  for that file under its source's current root
  ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)), when that
  write left the bytes the file holds now. Otherwise it is absent: the file
  was written outside artidir, or before what history keeps, or history
  cannot be read — which leaves every fill without a writer and fails
  nothing else of the call. A writer is information, never a state.
- A file's digest — its `revision` and `data` for a file that is not JSON,
  or too large to hold — is taken once while the file stays as it is: the
  core knows it again by the file's identity, size, and time, so reading
  the agents each minute digests only what changed.
- `expect` on a fill is the expectation that holds it: its own, or the
  card's ([`format.md` §3.1](format.md#31-agent-cards)); it is absent when
  neither has one, or when the fill is not readable. `late` is given with
  `expect` and a `file`: whether the file's `modified` is further in the
  past than that expectation, by the core's clock — a time in the future
  counts as now, and a file without a time is late. A fill without a file
  is not late: nothing says when it began.
- `runs` holds the agent's run records
  ([`format.md` §3.2](format.md#32-run-records)): the regular files in
  `runs/` directly inside its folder whose names are so formed, the newest
  `AgentRunsRead` by name, newest first, each the caller may read. It is
  absent when there are none. A record that is not valid carries only its
  `ref` and `valid: false`; a valid one carries its `start`, `end`,
  `outcome`, and, when it has them, `job` and `note`. Its `steps` and
  `wrote` stay in the file. `truncated` is set when the folder's listing
  stopped early.
- `lastWrite` is the latest `modified` of the card's files. `state` is
  given only when every fill is readable, and it is the first that holds:

| `state` | When |
|---|---|
| `invalid_data` | A fill's file is `invalid_json` or `schema_mismatch` |
| `failed` | The newest valid run record's `outcome` is `failed` or `interrupted` |
| `not_seen` | No fill has a file |
| `on_request` | No fill has an `expect`: neither the card nor any fill gives one |
| `on_time` | No fill is `late` |
| `late` | Otherwise: a fill it holds to an expectation is `late`, though another may have just been written |

### What waits

`catalog.waiting` returns, for each app `catalog.apps` lists whose valid
manifest names a waiting file
([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)),
in that order, what waits for the user there now
([decision 47](../docs/decisions.md#47-what-waits)). It shows no more than a read would: an app whose
waiting file the caller may not read is left out. An app with nothing
waiting is still listed, so a window knows which files to watch for the
first item. `WaitingApp`:

```jsonc
{
  "app": "main:apps/desk",
  "waiting": { "ref": "main:apps/desk/data/waiting.json", "revision": "sha256:…", "state": "valid" },
  "outbox": "main:apps/desk/data/outbox",          // when the manifest names one
  "receipts": "main:apps/desk/data/receipts.json", // when the manifest names it
  "mayAnswer": true,
  "items": [
    {
      "id": "run-42", "digest": "sha256:9f2c", "since": "2026-12-19T10:14:00+03:00",
      "title": "Run cargo test in the project folder", "kind": "allow",
      "answer": { "id": "a-72449e00c33658fb97246f6bf6663dd5", "status": "pending", "by": "device" }
    }
  ]
}
```

- `waiting` is the file's Ref, as listed; `revision` and `state` are the
  file's, as a read gives them, and absent while nothing is there. The
  file is read on each call, up to `WaitingFileMaxBytes`, and only where
  it resolves in the app's `data/` — the folder of that name in the app's
  folder as it resolves, so a `data/` that is a link holds nothing these
  calls read — where the app's rules apply to it. One that is larger, not
  JSON, or not its shape gives its `state` — `too_large`, `invalid_json`,
  or `schema_mismatch` — and no items; one that leads out of the app's
  `data/`, or cannot be read, is `unreadable` and gives nothing more. A
  manifest's path too long to be a Ref below the app gives no Ref: the
  file's is `unreadable`, and an outbox or receipts so named is not
  given. Nothing about the file fails the call, and the app stays valid
  and writable.
- `outbox` and `receipts` are the Refs the manifest names, for a window to
  watch. `mayAnswer` is true when the manifest names an outbox and an
  answer the caller creates there would be refused neither by its grants
  — for a device, it may write in that app — nor by the app's rules — a
  manifest ignored, a schema unavailable — nor for leading out of the
  app's `data/`: what `waiting.answer` checks before it reads the item.
  What only the create can tell, a `data/` already full, it leaves to
  the create.
- `items` are the file's own, in its order, with `detail`, `options`, and
  `multi` where the file holds them: at most `WaitingListMaxItems` across
  the apps. Once the list holds that many, each app after is still
  listed, by its Refs and `mayAnswer`, with no items and no `revision` or
  `state`: its file and its receipts are not read. `truncated` says there
  were more, an app's file was not read, or `main:apps` held more apps
  than `catalog.apps` gives, and a window reads the rest from each file
  by its Ref. `id`, `digest`, and each option's `id` are given
  exactly as the file holds them, to send back and never to show.
  `title`, `detail`, and each option's `text` are untrusted text, given as
  a tile's line is, without the characters that move or hide text:
  `title` and an option's `text` on one line, and `detail` with its lines
  kept, each line break one `\n` and every other control character a
  space. An item whose options break the format's rules — one with an
  empty `text`, two under one `id`
  ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits))
  — is given in its place with `unreadable: true` and without `options`
  or `multi`: it takes no answer, and takes its place among
  `WaitingListMaxItems`. The rest of the file is read as it is, and its
  `state` is `valid`.
- `answer` is there when an item of a kind other than `see` was answered
  at its digest: the outbox holds the file whose id that item and digest
  give ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)),
  or the receipts hold that id, whatever status they give it. Finding it
  is one lookup by name and one in the receipts, never a listing. It
  gives the `id`, the receipt's `status` once there is one the format
  knows, and `by`: the principal kind of history's record of the file's
  creation, under the Ref the file resolves to and its source's current
  root ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)), while
  the file is there only when that creation left the bytes it holds now.
  `by` is absent when history has no such record — the file was written
  on the disk past every door — or cannot be read. Like `writer` in
  `catalog.agents`, it is information and never a state: absent, it
  means not known to be the user's. The receipts are not guarded, so
  whoever may write the app's `data/` can put an answer's id there and
  show the item answered; such an item names no answerer, and forges no
  answer, since a carrier acts on outbox files alone. The receipts
  are read up to `WaitingFileMaxBytes` and in the app's `data/`; receipts
  that are missing, larger, or not JSON hold none.
- A window keeps the list current by watching what the call gave
  ([`events.md` §4](events.md#4-consumers)).

`waiting.answer` makes the answer to an item: the outbox file of the id
the item and the digest give, holding `version`, that `id`, `at` (now, in
UTC), `kind` `answer`, `item`, `digest`, and the value, as indented JSON.
`app` is the app as listed. It creates that file exactly as `file.create`
would — the same check of the caller's grants on that Ref, the same shape
check, no clobber, the same record in history, which names the caller — so
it grants nothing that call does not, and it is kept to the app's `data/`:
the file and each folder it makes must resolve there. It refuses, in this
order:

- `forbidden`, with the app's Ref, when the caller may not read the app,
  as asked or as it resolves, since the call reads its manifest;
- `not_found`, with the app's Ref, when nothing is there or it is no app,
  or its valid manifest names no outbox or no waiting file, or names one
  whose path, or the answer's below it, is too long to be a Ref;
- `forbidden` as `file.create` would for the caller's grants
  (`not_granted`) or the app's rules (`read_only`), and with
  `detail: "link"` when the outbox, or the folder above it that is there,
  leads out of the app's `data/`, and what the disk refuses on that way
  as `file.create` would, `unavailable` above all, never as a `link`: the
  checks `mayAnswer` makes;
- `not_found`, with the waiting file's Ref, when that file is not there
  with its shape, or the item is not in it now;
- `conflict`, carrying the waiting file's `current` revision, when the
  item's digest is no longer the one given, so the window reads again and
  the user sees what changed;
- `exists`, with the answer's Ref, when the outbox holds its file or the
  receipts hold its id;
- `invalid_params` when the value is not what the item takes: `allow` for
  kind `allow`, `text` for `text`, and for `choose` the ids of its
  options, each once, and one unless it is `multi`; its `pointer` is
  `/allow`, `/choice`, or `/text`, or `/item` for an item of kind `see`,
  which takes none, and `/item` with `detail: "unreadable"` for an item
  the list gives as `unreadable`, which takes none either.

The digest check is a courtesy to the user, not the guarantee: the item
may change after it, and whoever carries out the outbox still gives an
answer only while the item has that digest.

`waiting.prune` removes, from the app's outbox, each file of kind `answer`
whose receipt is settled — a status the format knows other than
`pending` — and gives how many it removed. It finds each by the id a
receipt holds, newest first, at most 200, never by a listing, and only in
receipts that have their shape, since it deletes on their word. Each file
is read up to `WaitingFileMaxBytes`, and one larger, or that resolves
outside the app's `data/`, stays. Each removal is a delete as
`file.delete` makes it: checked against the caller's grants, made under
the revision read, kept in history, and kept to the app's `data/`. No
transaction spans them: a file that changed or went since it was read is
left for the next call, and a call that stops or fails part way says, as
`removed` in its error's `data`, how many it removed. A file of another kind, one with no receipt, and
one whose receipt is `pending` or unknown to the format stay. It refuses,
in this order, with `forbidden` when the caller may not read the app;
with `not_found` when nothing is at `app`, it is no app, or its valid
manifest names no outbox or one whose path is too long to be a Ref; and
with `forbidden` when the caller may not delete in that outbox, or
`detail: "link"` when the outbox leads out of the app's `data/`, and
what the disk refuses on that way as `file.delete` would.

### Sending to an app

`inbox.send` puts `text`, word for word, in a new file of the folder an
app takes text in ([`format.md` §3.8](format.md#38-what-an-app-takes)):
one call, one file, as the user's window sends what they chose to send
([decision 52](../docs/decisions.md#52-sending-between-apps)).
`to` is the app as listed. The file is named by the time of the call in
UTC, `YYYYMMDD-HHMMSS`, and the manifest's `ext`, as
`20261221-093000.txt`; when a file holds that name, the first of
`YYYYMMDD-HHMMSS-2`, `-3`, … that none holds, so two sends in one second
make two files and neither replaces anything. The call creates it
exactly as `file.create` would — the same check of the caller's grants on
that Ref, the same walk of the folders above it for the grants judged at
the write, no clobber, the same record in history, which names the caller,
and the same notice to the watch, which tells the caller's own window
nothing ([`events.md` §3](events.md#3-self-write-echo)) — so it grants nothing
that call does not, and it is kept to the app's `data/`: the file and
each folder it makes must resolve there. The caller must also be one that
may write the app's `data/` as a whole: the shell, or a device whose
grants cover it, which those of an app the user gave it do, for that app
and an app inside its `data/`
([decision 40](../docs/decisions.md#40-devices)).
A device's documents grant sends nowhere, even to a folder that came to
hold code after the device connected, where its `file.create` may make a
document in `data/`: the call is narrower there on purpose.
It refuses, in this order:

- `forbidden`, with the app's Ref, when the caller may not read the app,
  as asked or as it resolves, since the call reads its manifest;
- `not_found`, with the app's Ref, when nothing is there or it is no app,
  or its valid manifest names no inbox, or names one whose path, or a
  file's below it, is too long to be a Ref;
- `too_large` when `text` is above `InboxSendMaxBytes` as UTF-8 bytes;
- `invalid_params`, with `pointer: "/text"`, when `text` is empty, holds
  a control character other than tab, line feed, and carriage return, or
  holds what the backstop refuses as showing the user other than what an
  agent reads: the override U+202D or U+202E; a tag character
  (U+E0000–U+E007F) outside the flags of England, Scotland, and Wales,
  the tag sequences Unicode recommends (U+1F3F4, then the tags of
  `gbeng`, `gbsct`, or `gbwls`, then U+E007F); two variation selectors in
  a row (U+FE00–U+FE0F, U+E0100–U+E01EF); or a carriage return not
  followed by a line feed. That is the backstop's list, not every way
  text hides: what real text needs passes — the joiners U+200C and
  U+200D, the marks U+200E, U+200F, and U+061C, the isolates
  U+2066–U+2069, and the embeddings U+202A–U+202C — and the window shows
  the text by the rule of [`cli.md` §2](cli.md#2-reports), which makes
  every invisible or direction-changing code point visible but where it
  means something, before the user sends
  ([decision 52](../docs/decisions.md#52-sending-between-apps));
- `forbidden`, `not_granted`, when the caller may not write the app's
  `data/` as a whole, before anything is said of the file;
- `forbidden` as `file.create` would for the caller's grants on the file
  (`not_granted`), the app's rules (`read_only`), or a folder above the
  file it cannot judge (`entry_unknown`), and with `detail: "link"` when
  the folder, or the folder above it that is there, leads out of the
  app's `data/`; and what the disk refuses on that way as `file.create`
  would, `unavailable` above all, never as a `link`. These and the one
  above are the checks `maySend` makes;
- what the create itself refuses, as `file.create` does: `too_large`
  when `data/` holds `DataMaxFiles` files, or what the disk refuses, at a
  name the call looks up as well, never as a full `data/`.

No name is ever replaced: a name taken between the call's look and its
create is skipped as one taken before. The text is not read for meaning,
and nothing is added to it: no sender, no time, no envelope.

### An app's contract and consents

`contract` (from `artifact.inspect` and `guest.open`):

```jsonc
{
  "kind": "app",
  "entry": "main:apps/tasks/app.html",
  "data": { "ref": "main:apps/tasks/data", "writable": true, "files": 12, "truncated": false },
  "schemas": [
    { "match": "board.json", "schema": "main:apps/tasks/schemas/board.v1.json", "state": "valid" }
  ],
  "network": { "hosts": ["api.example.com"], "consent": "required" },  // not_needed | required | granted
  "folders": [                                                          // absent when the manifest asks for none
    { "name": "labs", "desc": "The labs to show on one page", "suggest": "main:apps", "folder": "main:apps", "consent": "granted" }
  ],
  "catalog": [                                                          // absent when the manifest asks for none
    { "name": "waiting", "desc": "The questions to show on one page", "consent": "required" }
  ]
}
```

The contract of an app follows [`capabilities.md` §4](capabilities.md#4-app-contracts).
`data.writable` is false while the manifest is ignored. `data.files` counts
the regular files in `data/`, at most `DataMaxFiles` (`truncated` past
it), never through a link below it; a `data/` that resolves outside the
app folder holds none. A schema's `state`
is `valid` or `unavailable`. `folders` lists the manifest's requests in
name order ([`format.md` §3.3](format.md#33-folders)): `consent` is
`granted` or `required`; `write`, given only for a request that asks to
write there as well, is the user's answer to that for the folder bound
now: `granted`, `declined`, or `required` while there is none; the bound
`folder` is given to the shell and to
a device, and never to a guest,
and `suggest` only while it names a folder the caller may read on this
machine.
`databases` lists the manifest's database requests in name order
([`format.md` §3.11](format.md#311-databases)): `consent` is `not_needed`
for one in the app's own `data/`, and `granted` or `required` for another;
`file` and `suggest` are given as a folder request's are.
`consent.bindDatabase` refuses a `name` the manifest does not ask the user
to choose (`invalid_params`), a `file` that is absent (`not_found`), and
one that is no SQLite 3 database (`unsupported`).
`consent.bind` refuses a `name` the manifest does not ask for, and a
`write` for a request that does not ask to write (`invalid_params`), a
`folder` that is absent (`not_found`), and one that
is not a folder (`unsupported`). `catalog` lists the lists the manifest
asks its page may read ([`format.md` §3.6](format.md#36-lists-a-page-may-be-given)):
`consent` is `granted` once the user gave the list to the app on this
machine, to the folder now at its Ref, and `required` until then, and
for a device always; `refused` says why the user's yes would be
refused now: `link`, a link takes the app's entry out of its folder or
into its `data/`, or the entry, found when the folder was read, could
not be reached as the contract was read; `data`, the app's page lies in another app's
`data/`; `source`, the app's page lies in a folder that another source
is, below the app's folder; `identity`, the system gives no birth time
for the app's folder. It says the first of these that holds, and is absent when the
list can be given. A `link`, `data`, or `source` the core judged, and
not one it counted for what it could not judge, ends the list given to
the folder
([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
`keys` lists the keys the manifest asks to use, in name order
([`format.md` §3.9](format.md#39-keys)), each with its `host`: `consent`
is `granted` while a key the user bound gives it, held for the folder
now at the app's Ref and bound at the host the manifest names for it
now, and `required` otherwise, and for a device always; the user's name
for the key, `key`, is given to the shell alone; `refused` is as a
list's, and a refused request gives no key.
`consent.bindKey` binds the user's key `key` to the request `name`, at
the host the manifest names for it, and replaces a key bound to it
before. It refuses a `name` the valid manifest does not ask for, and a
`key` that is not a key's name (`^[a-z0-9][a-z0-9-]{0,63}$`), with
`invalid_params`, and an app whose `refused` says so as `consent.catalog`
refuses a list. The core keeps the user's name for the key, never the
key, and cannot tell which keys the user holds: the shell offers those
`artidir-keys` keeps for that host, and the program refuses a key bound
to another
([decision 53](../docs/decisions.md#53-keys)).
`consent.revoke`, `consent.unbind`, `consent.unbindDatabase`, and
`consent.unbindKey` take back as `consent.catalog` takes a list back:
without reading the contract, whatever is at `ref`. Binding a key and
taking it back never touch the app's network consent, nor it them.
`consent.catalog` with `granted: true` gives the app the list `name`, and
refuses a `name` its valid manifest does not ask for (`invalid_params`),
an app whose `refused` is `link` (`forbidden`, detail `link`, with
the entry's Ref), and one whose `refused` is `data`, `source`, or
`identity` (`unsupported`);
with `granted: false` it takes the list back without reading the
contract, whatever the state of the folder at `ref`, its `data/`, or
its manifest, and at a Ref where no app is too; it gives the contract
where one can be read now, and none otherwise. The app's network consent
and bound folders stay as they are. A data file's `state` (in bridge results) is one
of `valid`, `invalid_json`, `schema_mismatch`, `unreadable`, `too_large`.

## 4. Notifications

| Method | Params | Sent when |
|---|---|---|
| `watch.invalidated` | `{ subscription, generation, refs, reason }` | Covered Refs changed; `reason` is `external`, `self` (the core's own write that succeeded, seen before or after it ends, within the bounds of [`events.md` §3](events.md#3-self-write-echo)), or `rescan` |
| `watch.health` | `{ state, detail? }` | Watcher state changes: `running`, `degraded`, `failed` |
| `source.changed` | `{ sources }` | Mount list or availability changed |

Generations are per subscription, strictly increasing. A consumer that sees a
gap re-reads everything it holds for that subscription.

`watch.invalidated` goes to the subscription's owner; `watch.health` goes to
the shell and to every principal holding a subscription. `source.changed`
goes to the shell alone, with the list `source.list` gives it, each time a
change of the source table changes that list — a mount, an unmount, a new
workspace folder, a source found available or unavailable when the table
is read again, or one found overlapping another or machine state; the table the core starts with sends nothing. A host takes them
from `Dispatcher::notifications`: one queue per principal, which a new call
replaces, holding at most 1,024 unread; what does not fit is dropped, and the
next generation shows the gap. Closing a guest ends its subscriptions and its
queue.

## 5. Errors

Errors use JSON-RPC error objects. `data.reason` is the stable machine value;
`message` is English prose for logs. A JSON value in `data` — a conflict's
current content — is the file's exact text, as in a result
([`refs-and-storage.md` §5.4](refs-and-storage.md#54-json-values-from-tools)).

| `code` | `data.reason` | Meaning | Extra `data` |
|---|---|---|---|
| -32600 | `invalid_request` | Malformed JSON-RPC | — |
| -32601 | `unknown_method` | No such method | — |
| -32602 | `invalid_params` | Params fail the schema, or a value is not what the item `waiting.answer` answers takes | `pointer`; for `waiting.answer`, `detail: "unreadable"` when the item's options cannot be read; for `arti_query`, `detail: "not_a_read"` or `"sql"`, with `message`, SQLite's own words, for the last |
| -32010 | `conflict` | `baseRevision` is stale, or the digest `waiting.answer` was given is no longer the item's | `current: { revision, content? }`: `content` in the form the request's content took — `file.write`'s `encoding`; for a tool's save, the JSON value (the file's exact text, as `arti_read` returns it) for `data`, a string for `text`, base64 for `base64` — when the file fits `WriteMaxBytes` (`MCPReadMaxBytes` for the `mcp` principal, which a read would not give more) and can take that form (valid UTF-8 for text, valid JSON for a value); never for a delete, nor for `waiting.answer`, whose `revision` is the waiting file's |
| -32011 | `not_found` | Ref does not exist; for `waiting.answer` and `waiting.prune`, also an app that names no outbox or waiting file, or an item not in it; for `inbox.send`, an app that names no inbox | `ref`; for `history.read` and `history.restore`, `detail: "not_recorded"` or `"gone"`; for `guest.open` and `app.state` with `at`, and each read of a guest of the past, `detail: "gone"` where history no longer holds what was there |
| -32012 | `forbidden` | Capability does not cover the op, a symlink escapes, the file is read-only (a `.json` file in `data/` whose schema is unavailable or whose app's manifest is ignored), or an agent's door made, changed, or removed an answer where only a window answers | `ref`, `op`, and `detail`, why: `not_granted` — the caller's grants do not cover the op there; `read_only` — an app keeps the file read-only, whatever the grants: it lies in the `data/` of an app whose manifest is ignored, it is a `.json` file there whose mapped schema is unavailable, or it is a path in the app's outbox folder that is no outbox file (said only to a caller that may read the file; any other is told `not_granted`); `link` — a symlink leaves the source or loops, or, for `waiting.answer`, `waiting.prune`, and `inbox.send`, leads out of the app's `data/`, or, for `consent.catalog` and `consent.bindKey`, takes the app's entry out of its folder or into its `data/`, or the entry, found when the folder was read, could not be reached as the contract was read; `workspace` — the workspace cannot be unmounted; `window` — the app says only a window answers it, and the `mcp` or `cli` principal made, replaced, or removed a file named as an answer in its outbox ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)); `overlap` — for `source.mount` and `source.setMain`, the folder is, is inside, or is around another source's folder that opens, available or not, so a file would have two Refs ([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)): `sources` names the sources it overlaps, the one it lies in or the ones it holds, and `ref`, where it lies in an available one and a Ref names it there, is the Ref it is reached at already; `machine_state` — for `source.mount` and `source.setMain`, the folder is, is inside, or is around artidir's machine state, and no path is given; `past` — a guest of the past asked for what is not a read of its moment: a write, a direct read, a watch, a report, an open, or a tool that reaches past its app, and, for `guest.folder`, a file of its folder, and for `guest.key`, a key ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)); `overlap_unknown` — for `source.mount` and `source.setMain`, where the folder lies against some sources, or machine state, cannot be told now: `sources` names those sources, and `machineState` is `true` where machine state is among them; `entry_unknown` — for a write, a create, or a delete that only grants judged at the write allow (one minted for an app inside an app, a create-only folder's, a device's documents), the core cannot tell the file from an app's entry or its code: a folder above it cannot be read now, its manifest is there and not valid, the entry one names is a link that reaches nothing, or the walk cannot judge it otherwise; fixing that folder, or writing the file elsewhere, lets it through ([`capabilities.md` §1](capabilities.md#1-model); said only to a caller that may read the file; any other is told `not_granted`) |
| -32013 | `too_large` | A cap in `limits.md` | `cap`, the name `limits.md` gives it (`WriteMaxBytes`); `limit`, its value; `actual` |
| -32014 | `invalid_json` | A `.json` file in `data/` is not valid JSON | `offset` |
| -32015 | `schema_violation` | A `.json` file in `data/` fails its schema, or the shape its app's manifest names for it ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)) | `pointer`, `keyword` |
| -32016 | `unavailable` | Source root cannot be opened, a file's content is not present locally, the volume or its quota is full, the system refuses the access, or the request's deadline passed or it was cancelled | `source`; for a file `ref` and `detail: "not_downloaded"`; `detail: "storage_full"` for a full volume or quota, or `"denied"` for a refusal of the system's — a read-only volume, the file's permissions, macOS's privacy settings — each with `ref` when a Ref names the file (machine state has none); for a stopped request `detail: "deadline"` or `"cancelled"`; for `arti_query`, the `detail` of [`bridge.md` §4](bridge.md#4-tools) |
| -32017 | `exists` | `file.create` target exists, or the receipts hold the id of the answer `waiting.answer` would make | `ref` |
| -32018 | `invalid_ref` | Ref or rel fails `refs-and-storage.md` §2 | — |
| -32019 | `unsupported` | Operation unsupported here (e.g. no atomic no-replace rename) | — |
| -32020 | `busy` | A budget is spent: a guest instance's requests in flight (`BridgeInFlightMax`), or, on the device listener, the devices served at once or a device's open guests (§1) | — |
| -32022 | `watch_limit` | `WatchMaxPaths` reached | `limit`, its value |
| -32603 | `internal` | Bug; logged with a correlation id | `correlation` |

Whatever its reason, the error of a `history.undo` or a `waiting.prune`
that stopped or failed part way also says what it did: the undo's `run`
and, as `files`, each file it handled before, as its answer would have
named them; the prune's `removed`.

No handler returns a bare string error. `internal` never carries a native
path or a stack trace over the wire.
