# Security

This file owns the threat model and the security review checklist. The
controls themselves are specified in the files each threat links to.

## 1. Assets

- The user's files in mounted sources (integrity first, then confidentiality).
- Unsaved input in guests and editors.
- The trusted shell and its helper channel to the core.
- MCP bearer tokens, each device's secret, and the key the device listener
  proves this machine with (`listener.key`).
- The keys the user named in `artidir-keys`, kept by the system's
  keychain or, where there is none, in the program's keys file.

## 2. Trust boundaries

```text
untrusted: artifact HTML/JS, Markdown, filenames, manifest text, data content,
           MCP client requests (until authenticated), anything a model sends,
           anything on the device listener (until a device authenticates, and
           what a device sends after: it holds only its grants), what a
           caller of artidir-keys gives it (a path, headers, a body, who
           the call is for), and what a service answers it
trusted:   core, shell code, host adapters, the user's explicit actions,
           artidir-query and artidir-run, artidir-keys with the system's
           curl and keychain tools at /usr/bin
```

## 3. Threats and controls

A threat's section says what the threat is, the control that answers it, what
is accepted of it, and the rules that own the control. Its number is its own:
other documents cite it, no number is used twice, and gaps are fine.

| # | Threat | Under |
|---|---|---|
| [T1](#t1-a-page-beyond-its-contract) | A page beyond its contract | Pages and their container |
| [T2](#t2-a-page-that-reaches-the-shell) | A page that reaches the shell | Pages and their container |
| [T3](#t3-a-page-that-sends-data-away) | A page that sends data away | Pages and their container |
| [T4](#t4-a-path-that-escapes-its-folder) | A path that escapes its folder | Files, folders, and history |
| [T5](#t5-a-lost-or-torn-write) | A lost or torn write | Files, folders, and history |
| [T6](#t6-exhausted-resources) | Exhausted resources | Files, folders, and history |
| [T7](#t7-manifest-text-as-an-attack) | Manifest text as an attack | Pages and their container |
| [T8](#t8-what-markdown-fetches) | What Markdown fetches | Pages and their container |
| [T9](#t9-a-web-page-against-the-mcp-server) | A web page against the MCP server | Agents and chats |
| [T10](#t10-prompt-injection-and-data-in-a-models-context) | Prompt injection, and data in a model's context | Agents and chats |
| [T11](#t11-native-paths-in-payloads) | Native paths in payloads | Files, folders, and history |
| [T12](#t12-unsaved-input-lost) | Unsaved input lost | Pages and their container |
| [T13](#t13-navigation-to-untrusted-content) | Navigation to untrusted content | Pages and their container |
| [T14](#t14-a-guest-that-hangs-or-crashes) | A guest that hangs or crashes | Pages and their container |
| [T15](#t15-a-manifest-that-widens-its-reach) | A manifest that widens its reach | Pages and their container |
| [T16](#t16-a-view-that-acts-for-another-app) | A view that acts for another app | Agents and chats |
| [T17](#t17-an-agent-that-destroys-data-or-code) | An agent that destroys data or code | Agents and chats |
| [T18](#t18-an-agent-that-makes-a-harmful-app) | An agent that makes a harmful app | Agents and chats |
| [T19](#t19-forged-or-flooding-diagnostics) | Forged or flooding diagnostics | Pages and their container |
| [T20](#t20-a-view-that-instructs-the-model) | A view that instructs the model | Agents and chats |
| [T21](#t21-a-link-from-outside-artidir) | A link from outside artidir | The command, the Mac app, and releases |
| [T22](#t22-files-the-user-did-not-pick) | Files the user did not pick | Pages and their container |
| [T23](#t23-grants-carried-to-another-workspace) | Grants carried to another workspace | Files, folders, and history |
| [T24](#t24-a-shell-action-that-reaches-another-program) | A shell action that reaches another program | Agents and chats |
| [T25](#t25-a-guest-that-keeps-the-shells-keys) | A guest that keeps the shell's keys | Pages and their container |
| [T26](#t26-data-kept-in-the-browser) | Data kept in the browser | Pages and their container |
| [T27](#t27-seeding-over-the-users-files) | Seeding over the user's files | Files, folders, and history |
| [T28](#t28-a-tunnel-to-the-mcp-host) | A tunnel to the MCP host | Agents and chats |
| [T30](#t30-text-that-drives-the-terminal) | Text that drives the terminal | The command, the Mac app, and releases |
| [T36](#t36-installing-the-command) | Installing the command | The command, the Mac app, and releases |
| [T37](#t37-a-development-build-that-ships) | A development build that ships | The command, the Mac app, and releases |
| [T38](#t38-an-agent-card-that-claims-reach) | An agent card that claims reach | Agents and chats |
| [T39](#t39-a-bound-folder) | A bound folder | What the user gives an app |
| [T40](#t40-the-device-listeners-port) | The device listener's port | Devices and other machines |
| [T41](#t41-reading-the-skill-at-launch) | Reading the skill at launch | The command, the Mac app, and releases |
| [T42](#t42-a-key-sent-elsewhere-or-shown) | A key sent elsewhere or shown | What the user gives an app |
| [T43](#t43-a-devices-restore-and-undo) | A device's restore and undo | Devices and other machines |
| [T44](#t44-devices-served-with-no-desktop-app) | Devices served with no desktop app | Devices and other machines |
| [T45](#t45-devices-managed-at-a-terminal) | Devices managed at a terminal | Devices and other machines |
| [T46](#t46-an-agents-proposals) | An agent's proposals | Agents and chats |
| [T47](#t47-one-file-under-two-refs) | One file under two Refs | Files, folders, and history |
| [T70](#t70-sending-text-to-an-app) | Sending text to an app | What the user gives an app |
| [T71](#t71-a-pages-offer-of-text) | A page's offer of text | What the user gives an app |
| [T72](#t72-an-app-that-uses-a-key) | An app that uses a key | What the user gives an app |
| [T73](#t73-a-binding-that-outlives-its-folder) | A binding that outlives its folder | What the user gives an app |
| [T74](#t74-a-guest-of-the-past-that-acts-now) | A guest of the past that acts now | Pages and their container |
| [T75](#t75-a-past-that-was-never-there) | A past that was never there | Pages and their container |
| [T76](#t76-a-file-a-guest-gives-the-user) | A file a guest gives the user | Pages and their container |
| [T77](#t77-files-brought-from-the-cloud) | Files brought from the cloud | Files, folders, and history |
| [T78](#t78-an-update-that-is-not-the-projects) | An update that is not the project's | The command, the Mac app, and releases |
| [T79](#t79-what-an-update-check-tells) | What an update check tells | The command, the Mac app, and releases |
| [T80](#t80-a-window-that-shows-another-machine) | A window that shows another machine | Devices and other machines |
| [T81](#t81-text-in-the-systems-notifications) | Text in the system's notifications | The command, the Mac app, and releases |
| [T82](#t82-an-agent-that-follows-its-folder) | An agent that follows its folder | Agents and chats |
| [T83](#t83-an-app-that-queries-a-database) | An app that queries a database | What the user gives an app |
| [T85](#t85-an-app-that-writes-in-a-bound-folder) | An app that writes in a bound folder | What the user gives an app |
| [T86](#t86-the-line-that-installs-on-linux) | The line that installs on Linux | The command, the Mac app, and releases |

### Pages and their container

#### T1. A page beyond its contract

Guest script reads or writes outside its contract.

**Control.**

- The app contract: read its folder, the folders the user bound to it (T39),
  and the databases its manifest names (T83), write its `data/`, and in a
  folder the user let it write in (T85), nothing else.
- `policy.Check` on every call.
- Exact `event.source`.

Rules: [`capabilities.md` §4](../spec/capabilities.md#4-app-contracts),
[`bridge.md` §1](../spec/bridge.md#1-transport)

#### T2. A page that reaches the shell

Guest reaches the shell or native bindings.

**Control.**

- One guest container (`WKWebView`, own process) per instance.
- The shell writes each envelope to the helper as one line, a raw line break
  in a guest's params sent as a space, so a guest cannot write an envelope of
  its own under another principal
  ([`api.md` §1](../spec/api.md#1-transport-neutral-envelope)).
- The shell has no web content.
- The host's message handler lives in a private content world, main frame
  only.
- The guest-host page relays only its frame's exact `event.source`.
- Sandbox without `allow-same-origin`.

Rules: [`rendering.md` §1](../spec/rendering.md#1-guest-container),
[`bridge.md` §1](../spec/bridge.md#1-transport)

#### T3. A page that sends data away

Guest exfiltrates data over the network.

**Control.**

- CSP `connect-src 'none'`, `img-src data: blob:`, `form-action 'none'`, no
  popups.
- With consent, the hosts the user accepted join `connect-src` and `img-src`,
  and no other host is reached (B-019).
- A worker takes the page's policy (B-027).
- Frame navigation refused (sandbox, `frame-src 'none'` in the guest-host
  page, navigation delegate).
- WebRTC off in every frame.
- Preconnect, prefetch, and speculation features off.
- DNS prefetch stopped by a content rule list that blocks ping loads, which
  WebKit asks before it resolves a hinted name.
- A launch self-check that keeps guests from running: always while the content
  rule list is not in place, and, where another control fails, until the user,
  told which channel is open, says otherwise.
- Level B probes for each.
- A page's thumbnail runs no script, yet a preconnect or DNS prefetch hint
  would still leave: thumbnails take the same header CSP and controls, and
  wait for the same self-check.
- The Markdown Read view and an SVG image take the same controls and wait for
  the same check, show only HTML the shell builds, and never load a web
  address (WebKit connects to an address the app loads before deciding).

Rules:
[`rendering.md` §2–2.1](../spec/rendering.md#21-channels-csp-does-not-close),
[§7](../spec/rendering.md#7-previews-and-thumbnails)

#### T7. Manifest text as an attack

Manifest text used as an attack (CSS injection via `accent`, huge names).

**Control.**

- Presentation text is data: parsed, clamped, length-capped, never
  interpolated into CSS or HTML.

Rules: [`format.md` §3](../spec/format.md#3-manifest-optional)

#### T8. What Markdown fetches

Markdown passive fetch (tracking pixels).

**Control.**

- Sanitizer strips fetching attributes.
- Links need explicit action.

Rules: [`rendering.md` §8](../spec/rendering.md#8-markdown-safety)

#### T12. Unsaved input lost

Unsaved input lost on close, reload, or a core helper crash.

**Control.**

- Native dirty-state guard.
- Clean-only automatic rebuilds.
- Guests keep candidates while the helper restarts.

Rules: [`bridge.md` §7](../spec/bridge.md#7-lifecycle),
[`api.md` §1](../spec/api.md#1-transport-neutral-envelope)

#### T13. Navigation to untrusted content

Navigation to untrusted content.

**Control.**

- The shell is native and navigates nowhere.
- Every web view's navigation delegate refuses navigations.
- External URLs open in the default browser after explicit action.

Rules:
[`bridge.md` §6](../spec/bridge.md#6-other-mcp-apps-requests-in-the-desktop-host)

#### T14. A guest that hangs or crashes

A runaway or crashing guest takes the app down.

**Control.**

- Each guest in its own web content process.
- The shell offers Reload.
- Other guests and the shell keep running.

Rules: [`rendering.md` §1](../spec/rendering.md#1-guest-container)

#### T15. A manifest that widens its reach

A manifest's text widens its app's reach, or an app with network consent sends
its data away.

**Control.**

- Manifest text grants nothing.
- An app never reads outside its folder and the folders and databases the user
  bound to it (T39, T83).
- Network hosts are requests the user grants per app and per exact list, for
  connections and images alone.
- In MCP Apps hosts, where a view runs under the shared `mcp` capability, no
  network at all.

Rules: [`format.md` §4](../spec/format.md#4-network),
[`capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[`mcp.md` §4](../spec/mcp.md#4-mcp-apps-resources)

#### T19. Forged or flooding diagnostics

Forged or flooding diagnostics.

**Control.**

- Rate-limited, size-capped, shown as text, never instructions.

Rules: [`refs-and-storage.md` §9](../spec/refs-and-storage.md#9-diagnostics)

#### T22. Files the user did not pick

A guest obtains files beyond what the user picked.

**Control.**

- The open panel and drops deliver only the files the user picks, as bytes and
  names, never a path, and only on the user's action.
- Folders are not offered.

Rules: [`rendering.md` §1](../spec/rendering.md#1-guest-container)

#### T25. A guest that keeps the shell's keys

A guest traps the user by swallowing the shell's keys (⌘W, ⌘R, ⌘Q).

**Control.**

- The container gives the menus' own shortcuts to the menus before the page
  sees them, all but Save (⌘S) and ⌘E.
- Those two and every other key reach the guest first.

Rules: [`rendering.md` §1](../spec/rendering.md#1-guest-container)

#### T26. Data kept in the browser

A guest keeps data in the browser, where it vanishes when the app closes or
reaches another instance, or loads files the host serves beside its entry.

**Control.**

- The guest's origin stays opaque: no storage, cookie, or service worker
  (B-023), and nothing a worker keeps for a later one (B-027).
- Each container has its own non-persistent data store.
- No file of an app is served to its guest by URL (B-024).
- A same-origin guest frame is refused.

Rules: [`rendering.md` §5](../spec/rendering.md#5-per-app-origin)

#### T74. A guest of the past that acts now

A guest of the past — a page the user may have replaced since, opened as it
was — writes, reaches the network, reads a list, answers what waits, reports
to an agent, offers text to send to an app, sends a request with a key the
user bound, opens something of now, or is sent a change.

**Control.**

- Its capability holds `read` and `list` in its app's folder and its bound
  folders alone: no data grant, no `open`, no `watch`, no host, so its
  policy's `connect-src` is `'none'` whatever the user consented to, and its
  contract binds no key.
- The core lets it call `core.hello`, `core.contract`, `watch.unsubscribe`,
  and `tool.call` with `arti_read`, `arti_read_many`, and `arti_list`. It
  refuses every other method and tool with `forbidden`, `detail: "past"`,
  before its params are judged, so a channel added later stays closed until it
  is named. It refuses `guest.folder` and `guest.key` for its instance so too,
  and no `artidir-keys send` starts for it.
- Its InitialState is not writable and grants no list or key.
- It records no `seen`.
- A window lists no `artidir/live`, `artidir/offer`, or `artidir/send` for it,
  refuses its `arti_send` without asking `guest.key`, drops its `offer`, so
  Send never shows for it, a device's window included, and refuses
  `ui/open-link`.

**Accepted.**

- It runs the page's script of that moment, which reads what its app and bound
  folders held then, as the page of now reads them now.

Rules: [`refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history),
[`capabilities.md` §4](../spec/capabilities.md#4-app-contracts),
[`bridge.md` §9](../spec/bridge.md#9-a-guest-of-the-past),
[decision 49](decisions.md#49-history-and-undo)

#### T75. A past that was never there

A guest of the past is shown a past that was never there — a guess before
history's reach or before it recorded the source, bytes history no longer
keeps, a write or a prune that raced the read, a manifest of the past that
grants what the user never gave — or more than its caller may read now.

**Control.**

- A moment is held only at or after the source's reach, history's oldest
  record of the source under its folder now, and the Ref's own reach, and is a
  second already ended.
- Before any, and for bytes not kept or that no longer match their digest, the
  read is `not_found`, `detail: "gone"`, for that read alone, and so it is
  where a record history holds cannot be read, or is not a record, which also
  moves the reach to its time; and `guest.open` before the source's opens
  nothing.
- A call takes the disk, then waits for the core's writes in those folders,
  then reads history, then the reach, since a write records its change while
  it holds that folder's lock and a prune keeps its moment before it takes the
  records, and a folder whose lock fails as one a write may hold makes its
  files `gone`.
- A listing of a source not held at the moment, or through such a folder, is
  `gone` whole.
- A file changed past the core between the records around the moment is
  `gone`.
- The entry the page opens with is the page artidir had by then: what the last
  record at or before the moment wrote or saw, whether or not a record follows
  it. It comes from the disk where that still holds those bytes, else from
  history, else it is `gone`. `guest.open`, the guest's tools and listings,
  and `app.state` all read it so.
- A listing gives a folder only where a file of the moment lies under it.
- Each read is checked against the guest's capability and its caller's on the
  Ref as it resolves now.
- The contract of now decides what may be read, never the manifest of `at`.
- A device opens it only where it may read now.

**Accepted.**

- A change made past the core is in no record: where none follows the moment a
  data file reads as it is now, and where records follow, one made between the
  last at or before the moment and the next makes its read `gone`.
- The entry is read as the disk holds it only where history holds no record of
  it at all.
- Writes of one millisecond that come back to a revision they left cannot be
  ordered by their chain.
- A file history no longer holds is still listed where the disk holds it, its
  read refused.
- History keeps no folder's identity, so where another folder now lies at an
  app's Ref, a guest of the past there may show the files of the folder before
  it at the same Refs.

Rules: [`refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history),
[decision 49](decisions.md#49-history-and-undo)

#### T76. A file a guest gives the user

A guest leaves a file on the Mac that the user did not choose, puts one over
another, or passes a program off as a document.

**Control.**

- It hands over bytes and a name and nothing else (`ui/download-file`).
- The native save panel shows only right after the user's click or key in that
  guest, once for each.
- The place, the final name, and a replacement are the user's in that panel,
  which shows the extension.
- Characters that hide or reorder a name are dropped, and a leading dot.
- The file is marked as one from elsewhere, so the system asks before it runs
  one.
- The guest hears only whether it was kept.
- A guest of the past is refused.
- An address is never fetched (B-029).

Rules: [`rendering.md` §1](../spec/rendering.md#1-guest-container),
[`bridge.md` §6](../spec/bridge.md#6-other-mcp-apps-requests-in-the-desktop-host)

### Files, folders, and history

#### T4. A path that escapes its folder

Path traversal, symlink escape, or a spelling that dodges a deny.

**Control.**

- Ref grammar.
- `cap-std` resolution.
- Symlinks followed only inside the root, absolute ones never.
- The resolved Ref taken from the open descriptor and re-checked by device and
  inode.
- Authority checked on the requested and the resolved Ref.
- Excludes and protected names matched folded (case, NFD).

Rules:
[`refs-and-storage.md` §2–3](../spec/refs-and-storage.md#3-secure-resolution),
[`capabilities.md` §2](../spec/capabilities.md#2-check)

#### T5. A lost or torn write

Lost update or torn write.

**Control.**

- Digest-guarded replace, temp + fsync + rename + dir fsync, parent-directory
  lock across artidir processes, no-clobber create.

Rules: [`refs-and-storage.md` §5](../spec/refs-and-storage.md#5-writes)

#### T6. Exhausted resources

Resource exhaustion (huge files, deep trees, message floods, pathological
patterns).

**Control.**

- Caps in `limits.md`.
- Per-instance in-flight budget.
- Scan truncation.
- Linear-time pattern matchers.

Rules: [`limits.md`](../spec/limits.md)

#### T11. Native paths in payloads

Native path leakage in payloads.

**Control.**

- Refs only on the wire.
- The conformance runner fails any response that contains the absolute path of
  its temporary source root.
- `internal` errors carry a correlation id, not a path.
- To show a file outside artidir, the shell asks the helper
  (`artifact.reveal`), whose reply is empty.

Rules: [`api.md` §5](../spec/api.md#5-errors),
[`conformance.md` §4](../spec/conformance.md#4-rules)

#### T23. Grants carried to another workspace

Moving the workspace carries grants, consents, or pins to other files at the
same paths.

**Control.**

- `source.setMain` clears every machine-local record keyed by a `main:` Ref
  after showing what it clears.
- History made under another root is never restored.
- Every process re-checks `sources.json` before each request.

Rules: [`refs-and-storage.md` §1](../spec/refs-and-storage.md#1-sources)

#### T27. Seeding over the user's files

Seeding writes over the user's files, merges into their folders, or brings
back what they deleted.

**Control.**

- Only into `main` once a folder is chosen, never into a mounted source, and
  never from the MCP host or a command, but for the core helper that
  `artidir device` starts, which tops the workspace up as the desktop's does.
- Each seed is published whole with a no-clobber create or a no-replace
  rename, so a path already taken stays as it is.
- Links out of the workspace are never followed.
- A seed recorded in `seeds.json` is never written again, and a `seeds.json`
  that does not parse seeds nothing.

Rules: [`refs-and-storage.md` §7](../spec/refs-and-storage.md#7-seeding)

#### T47. One file under two Refs

One file is reached under two Refs — a folder mounted inside or around another
source's, or the same folder by a second path — so a grant, consent, record,
history entry, or watch made under one source governs files the other's
records also govern; or a source is, lies in, or holds machine state, so a
principal granted that source writes the grants and consents kept there.

**Control.**

- `source.mount` and `source.setMain` refuse a folder that is, is inside, or
  is around machine state's folder, or a source's folder that opens, available
  or not. They judge by the folders held open, read again at each mount, never
  by the path typed: by device and inode, by the folders above, and by the
  paths the system keeps, on macOS also the one with no firmlink in it
  ([`refs-and-storage.md` §1](../spec/refs-and-storage.md#1-sources)).
- They refuse, too, a folder whose place cannot be told, and take back a mount
  that the table built after it would not have kept.
- A source's own folder by another path answers that source.
- A table read from `sources.json` lists a source over machine state
  unavailable, then keeps the earlier of two that overlap, `main` first,
  naming it only to a caller shown the other.
- Sources given to a process are refused at start, as is one whose place
  cannot be told.
- A source listed unavailable is opened by its path again at each table.
- `doctor` warns of each.
- The device rule of
  [`capabilities.md` §3](../spec/capabilities.md#3-principals-and-minting)
  stays as a second line.

**Not reached.**

- A folder moved on disk after a table opened it, which that process reaches
  under both until it opens the source again.
- A folder that opens after a table was built, until the next table.
- A bind mount or FUSE loopback of a folder in another source, and a share
  mounted twice.
- A source a table keeps where its place cannot be told, as one mounted at
  once with a `source.setMain` that cannot be told apart from it, or one whose
  mount could not be taken back.
- An agent that may create files in a source can make the folder that an
  earlier source's entry names, so the next table lists the later source not
  available, though no file gains a second Ref.

Rules: [`refs-and-storage.md` §1](../spec/refs-and-storage.md#1-sources),
[decision 57](decisions.md#57-sources-never-overlap)

#### T77. Files brought from the cloud

A read brings from the cloud what the user did not open, a file its caller may
not read, or so much or so slowly that artidir stops answering.

**Control.**

- Only `file.read` with `download` and `arti_read` bring a file, one each, and
  only in the desktop's helper and the device listener, on macOS.
- The read is judged on the resolved Ref and the size before the system is
  asked.
- The fetch runs on a thread of its own, waited for `DownloadWaitSecs` at
  most, `DownloadsMax` at once.
- Every other thread of the core refuses to download.

**Accepted.**

- An app or a device may bring, one by one, each file it may read.

Rules:
[`refs-and-storage.md` §3](../spec/refs-and-storage.md#3-secure-resolution)

### Agents and chats

#### T9. A web page against the MCP server

Local web page attacks the MCP HTTP server (DNS rebinding, CSRF).

**Control.**

- Loopback bind to an address, never a name.
- A bearer token, compared in constant time and never logged, from a file only
  its owner may read: a regular file of this user's, with no group or other
  bits and no access control list, checked on the one descriptor it is read
  from, never through a link.
- That file is made in a fresh staging folder of the owner's alone and
  published by a rename that never replaces, so no name another user can reach
  ever points at it while it could carry a list
  ([`mcp.md` §1](../spec/mcp.md#1-transports)).
- `Host` is the bound address or `localhost`, with the bound port, and
  `Origin`, when there is one, is `http://` and one of those, both checked
  before the SDK reads a byte.
- No CORS allowance.
- A bounded body.

Rules: [`mcp.md` §1](../spec/mcp.md#1-transports),
[`mcp.md` §6](../spec/mcp.md#6-security)

#### T10. Prompt injection, and data in a model's context

Prompt injection through artifact text into a model; user data pulled into
model context.

**Control.**

- Artifact text is never system content.
- Tool descriptions written by the host, never from a manifest's `desc`.
- Provenance prefix.
- InitialState carries no content.
- Agents read nothing until the user shows it.
- Apps exposed only when visible.
- Writes only within the `data/` of apps the user made editable, the non-data
  files of apps the user made changeable, create-only folders, and new app
  folders.
- A create-only folder's create makes no file that a manifest above it names
  as its entry, and none outside the `data/` of a folder that holds code or an
  agent's card. It walks the folders above at the write, and one it cannot
  tell refuses it ([`capabilities.md` §1](../spec/capabilities.md#1-model)).

Rules: [`mcp.md` §2](../spec/mcp.md#2-grants),
[`mcp.md` §6](../spec/mcp.md#6-security)

#### T16. A view that acts for another app

One app's view in an MCP Apps host acts for another app, or the model calls an
app-only tool.

**Control.**

- Bounded by the Agents settings, which read nothing by default, and by the
  absence of network for views.

**Accepted.**

- Hosts do not identify views, so calls run under the `mcp` capability.

Rules: [`mcp.md` §6](../spec/mcp.md#6-security)

#### T17. An agent that destroys data or code

An agent destroys data or code by writing or deleting.

**Control.**

- Writes and deletes stay inside apps the user made editable or changeable.
- Every replace and delete keeps the previous bytes in machine-local history,
  and every entry artidir renders is recorded (`seen`), and, while the
  desktop's helper runs, the version an app's own files had, even when a
  coding agent rewrote them on disk.
- The user restores, in the window or on a device that may write there (T43).

Rules: [`refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history)

#### T18. An agent that makes a harmful app

An agent creates or changes an app to do harm.

**Control.**

- Creating apps and changing their code are off until the user allows them.
- An app reads only its own folder and the folders and databases the user
  bound to it, writes only its `data/` and the folders the user let it write
  in (T85), and has no network until the user consents to its exact host list,
  whoever wrote its code.
- It never replaces a folder.
- A write to `arti.json` must be a valid manifest.

Rules: [`mcp.md` §3](../spec/mcp.md#3-tools),
[`format.md` §2](../spec/format.md#2-what-an-app-may-do)

#### T20. A view that instructs the model

An app's view in an MCP Apps host instructs the model through that host
(`ui/message`, `ui/update-model-context`).

**Control.**

- Apps are exposed only when the user makes them visible.
- `artidir check` flags entries that use these requests (`talks_to_model`).
- The desktop host refuses both.

**Accepted.**

- artidir never sees that traffic.

Rules: [`mcp.md` §6](../spec/mcp.md#6-security),
[`format.md` §7](../spec/format.md#7-validation)

#### T24. A shell action that reaches another program

A shell action outside artidir carries app text into another program, or
damages another program's settings.

**Control.**

- The Agents section's Copy Prompt fills a fixed text the shell writes with
  only what the core computed — Refs, times, a state — never text from a card,
  a manifest, or any file, and shows the whole prompt, editable, before it is
  copied.
- "Add to Claude Desktop" shows its entry first, writes only on the user's
  word and only onto the bytes it showed, keeps every other byte, and leaves a
  file it cannot parse strictly alone.
- "Install Agent Skill…" shows what each place agents read skills from will
  get, writes only where a place still holds what it showed, replaces only a
  link to the skill in an app's bundle or a copy whose marker is a file of its
  own, never another link, a file, or an unmarked folder, and moves a replaced
  copy to the Trash.

Rules: [`api.md` §3](../spec/api.md#3-methods),
[`mcp.md` §2](../spec/mcp.md#2-grants),
[`cli.md` §4](../spec/cli.md#4-distribution),
[decision 33](decisions.md#33-agents-and-their-cards)

#### T28. A tunnel to the MCP host

A tunnel the user runs exposes the MCP host beyond the Mac.

**Control.**

- artidir ships no remote access: `--http` binds loopback only and admits only
  its own `Host` and `Origin` with the token.
- The documented pattern puts an access proxy that admits only the owner in
  front of an outbound tunnel that presents the loopback `Host`.
- The token reaches the server only after that admission and never appears in
  a URL.
- The Agents settings bound what any client reaches.

Rules: [`mcp.md` §1](../spec/mcp.md#1-transports),
[`hosts/mcp/README.md`](../hosts/mcp/README.md#optional-remote-pattern-documented-not-built)

#### T38. An agent card that claims reach

An agent card claims reach, or shows its reader what that reader may not read.

**Control.**

- A card is untrusted text that grants nothing: `fills` is a claim shown to
  the user, never reach, and on an app the card is inert.
- A malformed card makes its manifest ignored.
- `catalog.agents` and `arti_inspect` return only the cards their caller may
  read.
- In `catalog.agents` a fill the caller may not read carries nothing but its
  Ref, and its card has no state.

Rules: [`format.md` §3.1](../spec/format.md#31-agent-cards),
[`api.md` §3](../spec/api.md#3-methods)

#### T46. An agent's proposals

An agent's proposal is taken for a write, reaches a reader it is not for,
piles up, or carries a write its accepter could not make.

**Control.**

- `propose` comes only from a named set the user made in the Agents settings,
  or from `artidir put --propose --as` a name they hold, and passes for no
  `write`, `create`, or `delete`.
- A proposal is judged as the write would be, meets every refusal it would,
  and changes no file.
- It is machine state, never in the workspace, kept under the source root it
  was made under.
- Only the agent that made it reads it in place of the disk, by Ref, and every
  other reader reads the disk.
- Each agent's proposals are bounded by count, bytes, and age.
- An id and a name are checked before they reach a path, and nothing in the
  store is followed through a link.
- Only the shell and a device answer proposals, each seeing only those for
  files it may read.
- An accept is the accepter's own write, judged first as a proposal of the
  level it was made under, for the app the grant it was made under was minted
  for, would be judged then, checked again under its capability and the rules
  of the agent's door, only at the Ref the proposal names and only while it is
  the version the caller saw.
- A reject drops only what its caller may write.
- The store's files are its owner's alone, and a set the user removes takes
  its proposals with it.
- `createApps` makes a new folder only directly under `main:apps/`, never
  inside an app.
- At a place a set proposes (`main:apps` itself, or `main:apps/<slug>` naming
  nothing yet), the new app's first files are written at once, and every write
  after that proposes.

**Accepted.**

- A name is not a proof, so a client configured with another agent's name
  proposes as that agent: within that agent's set over MCP; through
  `put --propose --as`, wherever `put` may write, under that name, which
  history and the window attribute to it.
- A set, or a grant to propose, holds an agent only at artidir's doors: one
  that can run commands on the machine can write the disk itself, or run
  `artidir put` without `--propose`.

Rules: [`refs-and-storage.md` §10](../spec/refs-and-storage.md#10-proposals),
[`capabilities.md` §2](../spec/capabilities.md#2-check),
[decision 50](decisions.md#50-named-agents-and-proposals)

#### T82. An agent that follows its folder

An agent that follows its folder runs what someone else wrote there.

**Control.**

- Off unless the user passes `--follow`, which says so and asks.
- A folder a grant of an agent, a device, or a guest could write in cannot
  follow: one that is an app, lies in one, or holds one or a `data/` folder,
  asked again each time it is taken.
- `status` says when a change was taken.

**Accepted.**

- A program or a sync tool that writes the disk as the user.

Rules: [`run/README.md`](../run/README.md#following-a-folder)

### What the user gives an app

#### T39. A bound folder

An app reads more than its own folder: a folder the user bound to it holds
more than they meant, the app sends it away, or a binding outlives what the
user chose.

**Control.**

- A manifest only asks, by name.
- Only the user's choice of a folder of a mounted source binds one, per app
  and per name, and a hint in the manifest grants nothing.
- A binding reads and lists, and writes only on a yes of its own (T85).
- The guest never learns where the folder is: it names its request and rels
  below it, and errors carry no Ref.
- The folder and network questions each name what the other has already been
  given.
- Taking a folder back ends it at once for a guest that is open, with every
  watch the guest made there.
- A request that a valid manifest drops ends its binding, so one added again
  is asked again.
- Unmounting a source or moving the workspace ends the bindings into it, in
  the records and for open guests, so a folder mounted later under the same id
  is bound to nothing.
- In MCP Apps hosts a binding grants nothing.

**Accepted.**

- An agent the user let change the app's code can have it read a bound folder
  for it, which the folder question says when that is on.

Rules: [`format.md` §3.3](../spec/format.md#33-folders),
[`capabilities.md` §4–5](../spec/capabilities.md#4-app-contracts),
[decision 38](decisions.md#38-app-folders)

#### T85. An app that writes in a bound folder

An app the user let write in a folder damages another app, plants code or
instructions there, or asks an agent for something in the user's name.

**Control.**

- A yes of its own, per app, per name, and per folder, off unless the user
  turns it on in the question.
- Taken back, it ends at once for a page that is open.
- The walk of the folders above each file, at the write, keeps it to an app's
  `data/`, out of every page, manifest, and agent's folder; no outbox,
  receipts, waiting file, or inbox of another app; no database, whoever fills
  it; no file agents read as instructions; no hidden name; the other app's
  schemas; a base revision for each replace and delete.
- History names the app, and one undo takes its writes back.
- None from a device's guest, a guest of the past, or in an MCP Apps host.

**Accepted.**

- An agent the user let change the app's code can have it write there for it,
  which the question says when that is on.
- Wrong data in the right shape.
- A file another program runs or publishes from a folder the user chose.
- An agent that watches a file there starts when the app saves it, as it does
  when the user does.

Rules: [`capabilities.md` §4](../spec/capabilities.md#4-app-contracts),
[decision 38](decisions.md#38-app-folders)

#### T83. An app that queries a database

An app reads more of a database than the user meant, writes in it, or runs a
statement that never ends; or a crafted file takes over what reads it.

**Control.**

- A manifest reaches one file: in the app's own `data/`, never through a link,
  or the one the user chose, after a question that says everything in it can
  be read.
- One statement, which an authorizer that denies by default lets only read, in
  a process of its own that is started with no environment and bounded in
  time, rows, bytes, and memory.
- The file's schema is not trusted, and no extension loads.
- No page writes in a database, and a device's guest queries only what the
  device reads.

**Accepted.**

- `artidir-query` runs as the user, so a flaw in SQLite that a crafted file
  reaches, one an app came with among them, reaches what the user can.
- A read can hold up the program that writes a database not in WAL mode, for
  at most `QueryMaxMs`.

Rules: [`format.md` §3.11](../spec/format.md#311-databases),
[`query/README.md`](../query/README.md)

#### T72. An app that uses a key

An app's page uses a key the user named in `artidir-keys`: it sends with it to
a host the user did not bind it at, learns the key or the user's name for it,
keeps sending once the user took it back or the consent away, or a page
someone else wrote, an MCP view, or a device's guest sends with it.

**Control.**

- A manifest only asks, by its own name, at one of its own `network` hosts.
- Only the user's choice in the desktop shell binds a key, at the host the
  request names then.
- The core keeps the user's name for the key and never the key, and carries no
  request (`tool.call` answers `arti_send` `unsupported`).
- Before each request the desktop host asks `guest.key`, which reads the
  contract again: a guest the shell opened, from the folder now at its app's
  Ref, the consent to the exact host list, the binding for that folder at the
  manifest's host, a host the guest may reach, and no refusal judged of where
  its page lies.
- The page gets the service's answer, never the user's name for the key, nor a
  code's message, which may hold it.
- The program withholds an answer that holds the key's own text.
- `artidir-keys send --host` refuses a key bound to another host (T42).
- An MCP Apps host never offers the tool, and a device's guest holds no key.

**Accepted.**

- What the key may spend or change at its host, the app may, while it stays
  bound.
- A service that echoes the key in another form, in part, encoded, or escaped,
  gives it to the page, so a binding is to a host the user trusts with the
  key.
- A request that has begun runs to its end when the user takes the key or the
  consent back.

Rules: [`format.md` §3.9](../spec/format.md#39-keys),
[`capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[`bridge.md` §4](../spec/bridge.md#4-tools),
[decision 53](decisions.md#53-keys)

#### T73. A binding that outlives its folder

A binding the user gave one app reaches past it: whoever writes its manifest
moves the request to another of its hosts under the same consent, a folder
made later at the app's Ref, or the same folder copied elsewhere, inherits it,
or a record that holds no folder identity is read as the new folder's.

**Control.**

- The record is machine-local, keyed by the app's Ref and the request's name,
  and held for the identity of the folder it was given to (inode and birth
  time).
- It keeps the host the request named, gives nothing while the manifest names
  another, and a valid manifest that does so, or stops asking, ends it.
- A yes to another folder at the Ref takes the keys, hosts, and folders given
  to the folder that was there.
- No birth time, no key.
- A record without an identity, as a core from before them writes it, gives
  nothing, and the app is asked again.

**Outside the model.**

- A folder moved into place, or given an earlier birth time by a program
  writing the disk directly, which could change the consent file as well.

Rules:
[`capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[decision 53](decisions.md#53-keys)

#### T42. A key sent elsewhere or shown

A caller of `artidir-keys send` gets a key sent elsewhere or shown: a path, a
header, a method, or a redirect that steers the request; a proxy, a
certificate, a TLS key log, or a `.curlrc` from its environment or home; the
key in an argument, the environment, a file, the log, an error, or an answer
passed back; a bindings or keys file changed, linked, or opened to others, or
another `HOME`, that leads a key to another host; a body or an answer that
never ends.

**Control.**

- The value is asked for only at a terminal, by the program itself without
  echo, given to a keychain's tool on its standard input, read back, and taken
  out again unless it was kept whole, and kept under its name and host
  together, so a binding leads a key only to its own host.
- The request goes to `https://<the bound host><path>` alone, with a path held
  to a URI's own characters and no `//`, fragment, or dot segment, the method
  one of five, the bound header refused in any case, and no header that frames
  or routes a request, or encodes or cuts its answer, settable.
- `curl` is started by its absolute path, `-q` first, with an environment of
  `PATH` alone, its configuration whole in a pipe of its own and a body on its
  standard input, each written before it starts, so a program stopped at any
  point leaves no `curl`, or one with the whole request: HTTPS only, no
  redirect, no proxy, no globbing.
- The key is read last and only from the store its binding names, and a store
  that fails says so and sends nothing.
- Each use is logged before `curl` starts, and one that cannot be is not sent.
- An answer that holds the key's text is withheld, and `curl`'s words lose the
  key before they are cut.
- Body, answer, and time are bounded, past which `curl`'s whole group is
  ended.
- The folder and each file are checked on their descriptor, never through a
  link, the owner's alone.
- It reads no variable but those `keys/README.md` lists, and none names a
  program it starts, or its folder but through `HOME` and, elsewhere than on a
  Mac, `XDG_CONFIG_HOME`. It runs as no root, sets the core file limit of
  itself and of each program it starts to 0, and links no network code.

**Accepted.**

- Any program running as the user can call it for any key, ask the keychain's
  tool as it does (on a Mac with no prompt, since the item trusts
  `/usr/bin/security`), or read the keys file where there is no keychain.
- A service may echo a key in part or in another encoding, which the check for
  its text does not find.
- A signal that ends the program leaves `curl` to finish its one request
  within the time bound, logged as begun.
- A body no pipe holds is in a file of the folder with no name, whose freed
  blocks may keep it on the disk.
- A Linux handler that cores are piped to is not held to the core limit by the
  kernel, and one that ignores it may keep a core.

Rules: [`keys/README.md`](../keys/README.md),
[`limits.md`](../spec/limits.md#artidir-keys),
[decision 53](decisions.md#53-keys)

#### T70. Sending text to an app

A window's `inbox.send` becomes a way to write where its caller may not, to
replace a file, to write outside the app's `data/`, or to carry words an agent
then takes for instructions.

**Control.**

- The call is the shell's and a device's alone.
- It reads the app first, and refuses a caller that may not read it before it
  says anything of it.
- It refuses first a caller that may not write the app's `data/` as a whole,
  so a device sends only to an app the user gave it and to an app inside such
  an app's `data/`, and never by its documents grant, even where that grant
  could make the file.
- It creates the file exactly as `file.create` would — the same grants, the
  same walk of the folders above for the grants judged at the write, no
  clobber, history naming the caller, the watch's echo — kept to the app's
  `data/`, a way there that leads out refused `link`.
- The core makes the name from the time and a suffix, never from the text, and
  skips a name taken, never replacing a file.
- The text is bounded by `InboxSendMaxBytes`, holds no control character but
  tab, line feed, and a carriage return before a line feed, and nothing that
  hides from the user what it says — an override, a tag outside the three
  flags Unicode recommends, two variation selectors in a row — and is written
  word for word, with no sender added.
- The manifest's `inbox` grants and narrows nothing and names one folder
  directly in `data/`, never the outbox.
- `catalog.apps` gives `inbox` only to a caller that may read the app.

**Accepted.**

- The words are untrusted, and any writer of the folder could have written
  them: an agent that fills the app reads them as data, as it reads an outbox
  file, which rests on the agent and the skill that tells it so.

Rules: [`api.md` §3](../spec/api.md#3-methods),
[`format.md` §3.8](../spec/format.md#38-what-an-app-takes),
[decision 52](decisions.md#52-sending-between-apps)

#### T71. A page's offer of text

A page uses its offer to put words in another app without the user, hides
words from the user that an agent then reads, floods the user with offers,
learns which apps take text or whether its offer was sent, names the Send
button itself, or changes the text between what the user saw and what is sent.

**Control.**

- `notifications/artidir/offer` answers nothing, sends nothing, and opens
  nothing by itself. The host keeps one offer an instance, the newest, as the
  text its one Send button holds, until the instance ends, and takes a text
  `inbox.send` would refuse as none
  ([`bridge.md` §5](../spec/bridge.md#5-artidir-extensions)).
- The host lists `artidir/offer` only while it implements the rest, an MCP
  Apps host never, and the client sends nothing where it is not listed.
- Send is the window's own button in a toolbar no guest draws or reaches, with
  no word of the guest on it.
- The user's click lists the apps that take text, without the app that offers.
  The sheet shows the app the text goes to, the hosts that app may send to,
  and the whole text as text, by the rule of `cli.md` §2, or the offer is
  declined. That rule makes every invisible or direction-changing code point
  visible but a selector, a joiner, or a flag's tags where it means something.
- What is sent is the text the sheet showed, taken at the click; the page is
  never asked again.
- The send is the window's `inbox.send`, judged under its own principal, whose
  core refuses, as a backstop for any window, an override, a tag outside the
  three flags Unicode recommends, two variation selectors in a row, and a lone
  carriage return (T70).
- The windows build Send in their own repositories, held to this section by
  the spec.

**Accepted.**

- A page may offer words made to mislead the user, or an agent that later
  reads the app they go to.
- The user reads them whole before sending, and an agent reads them as data.

**What hidden characters can carry.**

- The core's backstop stops only the dense encodings: runs of joiners, or
  invisible characters it does not name (U+200B, U+2060, U+FEFF), can carry
  whole sentences in binary; a variation selector after each visible character
  carries a byte a character; and the isolates and embeddings it keeps can
  reorder what is shown, so that words read in another order than written.
- What binds is the window's rule, the core's own with the same tables, which
  makes all of these visible or declines the offer.
- It keeps a selector only after a character Unicode gives it a meaning on, so
  a selector after each visible character carries nothing hidden.
- What it keeps can still carry a bit where Unicode gives it a meaning, in
  four places.
- A selector after a character with variation sequences; after a digit, `#`,
  or `*`, only U+FE0F in a keycap, so a number carries none.
- A non-joiner between letters that join.
- A joiner or a non-joiner between a virama and a letter, which chooses how
  the two are drawn.
- A joiner after one of the six consonants and viramas Unicode later encoded
  the joined form of as one letter, five Malayalam chillus (Table 12-43 of The
  Unicode Standard) and the Bengali khanda ta, which draws that letter or the
  two apart.
- A word of Latin letters carries none of them.

**Accepted of hidden characters.**

- A joiner or a non-joiner after a virama is kept before any letter, so also
  where it chooses nothing drawn: before a letter of another script, as U+0915
  U+094D U+200C U+0061 or U+0915 U+094D U+200D U+6F22, and after Thai's
  phinthu, as U+0E1A U+0E3A U+200C U+0E01.
- Each such virama, which shows dangling, carries a choice of three, about 1.6
  bits; matching the two letters' scripts would close the first, and needs the
  Script and Script_Extensions data the rule does not hold.
- A joiner between two Extended_Pictographic characters is kept whether or not
  they make a sequence Unicode recommends, so U+00A9 U+200D U+00AE carries a
  hidden bit a pair; that is accepted so that a minimally qualified sequence,
  as U+1F3F3 U+200D U+1F308 without its U+FE0F, still draws as the emoji it
  names.
- A skin-tone modifier is kept: it draws as a visible swatch, and hides
  nothing.

Rules: [`bridge.md` §2, §5](../spec/bridge.md#5-artidir-extensions),
[decision 52](decisions.md#52-sending-between-apps)

### Devices and other machines

#### T40. The device listener's port

Something that reaches the device listener's port — a carrier the user runs,
or a local program — speaks as the shell, as another device, or as another
connection's guest, guesses a secret, or holds connections open.

**Control.**

- Loopback bind to an IP literal, in a process apart from the shell's helper,
  so the shell's principal is never on a socket.
- A secret of 32 random bytes per device, kept on the Mac only as its digest,
  compared in constant time, never logged.
- The pairing link that carries it is shown once beside it and kept nowhere.
  The Mac never takes it: a link opened there opens nothing, and its text is
  never shown or logged ([`cli.md` §5.1](../spec/cli.md#51-the-pairing-link)).
- The pairing link carries the fingerprint of the listener's own key, and a
  device that has it sends its secret and takes content over TLS from a
  listener that proves it holds that key, and from nothing else, so whoever
  answers in the Mac's place, the carrier among them, learns nothing.
- Each hello checked as it arrives and answered at once, never locked out,
  since a guess at a 256-bit secret needs no wait to fail.
- `as` names only this connection's device and the guests it opened.
- One connection per device.
- A line, a hello, idle time, connections, guests per connection, and what a
  connection queues to run and to be written bounded, and a line not written
  in time cuts it.
- Any change to a device's record, and the listener turned off, end its
  connection. The listener sees it within 100 milliseconds and one look of the
  record, though nothing moves on the connection. From then nothing it sent
  that has not started runs, no notification reaches it, and a request already
  running stops at its first step, between any two files and before each
  change. Each request that began is answered within `GuestRequestMaxSecs` of
  the listener's seeing the change, and past that the connection is cut
  ([`api.md` §1](../spec/api.md#1-transport-neutral-envelope)).
- A device holds what its record gives it and nothing else
  ([`capabilities.md` §3](../spec/capabilities.md#3-principals-and-minting)).
  It holds `read`, `list`, and `watch` on `main` and on each mounted source
  the user gave it, only one mounted now, never one that touches machine
  state. It writes in `main` what the user gave it and, in each source the
  user gave it documents in, Markdown and text files, under the rules
  documents have in `main`. The user gives each by name, or every one, later
  ones too, by one choice.
- Its documents, in `main` and in a mounted source alike, are never at the
  source's top, in an app's or an agent's folder, or an agent's instructions,
  and it deletes none. It has none in a mounted folder that touches the
  workspace, nor in a source that a walk does not see whole. Each write walks
  the manifests above it, so it makes no file one names as its entry, and none
  outside the `data/` of a folder that holds code, or an agent's card, though
  it came to after the mint.
- Never `mount`, `prefs`, or `open`, and its guests hold no consented host,
  and a folder bound to their app only where the device reads it, until the
  user takes it back.
- Unmounting a source takes it from every device first, so a folder mounted
  later under its id is no device's but one given all that comes later.

**Accepted.**

- While a device may reach the Mac, the listener stays up with no window of
  artidir open, until the user quits it.
- A device that keeps sending while its record changes may lose a reply to a
  stream reset over what it sent, as on Linux.
- A secret that leaks onto the carrier reads the workspace and each folder its
  device was given, hidden names left out, and changes or adds Markdown and
  text files where its device was given documents, deleting nothing, with what
  it replaced kept in the Mac's history.
- A device given documents may change a file that an agent's instruction file
  names to be read with it (`@notes/rules.md`), or one a tool reads by a name
  not on the list, and so reach what that agent does.
- A pairing link pasted elsewhere, or a photo of its QR code, is the secret
  there, and another app on the phone may claim the scheme.
- The listener's key file is its owner's alone, and a program that runs as
  the user reads it as it reads the workspace.
- A device paired without a fingerprint sends the secret and the content as
  the carrier carries them, so the documents name only one that encrypts
  between the user's own devices.

Rules: [`api.md` §1](../spec/api.md#1-transport-neutral-envelope),
[`capabilities.md` §3–5](../spec/capabilities.md#3-principals-and-minting),
[decision 40](decisions.md#40-devices)

#### T43. A device's restore and undo

A device, or whatever holds its secret, uses `history.restore` or
`history.undo` to write where its own calls could not — another app's data, an
agent's instructions, another app's receipts — or to remove a document, a file
no run made, or one changed since.

**Control.**

- Each file is judged by the check the device's own `file.write`,
  `file.create`, or delete would meet on the Ref the selection wrote, and
  checked again on the file as it resolves, a link refused as a link is.
- What it may not write is `refused` in its plan and its undo, with the
  refusal.
- A `refs` naming a file it may not write refuses the whole undo, and a device
  that may write nothing undoes nothing.
- Only the files it may read are judged, so none it may not read is named to
  it.
- A removal only under a `{ run }` selection, of a file that run made, still
  as that run left it with no write recorded on it since, in the `data/` of an
  app it may write, where it already holds `delete`, never a document.
- `file.delete` is never its.
- Each write is recorded as the device's, under the name the user gave it, in
  a run the core mints, with what it replaced or removed kept in history, so
  the shell, or the device, undoes the undo.
- Once the listener has seen a change to the device's record (T40), an undo
  stops at its first file: what it put back stays put back, recorded, and
  named, with its run, in the error. A restore that has not reached its change
  makes none.

**Accepted.**

- A change to the record that the listener does not see, as T45 says, stops
  nothing until the next.
- A request cut short — its connection replaced, idle, a line not written in
  time, or replies owed past `GuestRequestMaxSecs` — stops at its next step
  and delivers no account of what it did: what it put back stays put back and
  recorded, and a plan made again shows the rest.
- The looks of one connection go one at a time across the read of
  `devices.json`, so a state folder that answers slowly delays that
  connection's looks, and the stop with them, and no other connection's.
- A write on a file after the run's whose record cannot be read, or that a
  clock stepped back stamped before the run's write, is not seen as later, so
  only the file's bytes, still as the run left them, keep the removal from
  taking it.
- A secret that leaks onto the carrier can take back an agent's run in the
  apps its device may write and restore their kept revisions, which the Mac's
  history puts back.

Rules: [`refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history),
[`capabilities.md` §3](../spec/capabilities.md#3-principals-and-minting),
[decision 54](decisions.md#54-cores-elsewhere)

#### T44. Devices served with no desktop app

A machine with no desktop app serves devices with `artidir serve`: the
listener outlives what the record now says, takes a port another program
holds, serves a record that cannot be read, outlives serve, or tells its log a
secret.

**Control.**

- It runs the listener that exists, `artidir core --listen`, with the same
  hello, bounds, principal, and grants, on loopback only, at the record's port
  and only while the record says on.
- It reads the record each second, and a change to whether it is on, its port,
  or a device's record ends the listener and every connection with it, so a
  removed device's idle connection, and its watches, end with that change.
- A record that is absent, cannot be read, or breaks a rule serves nothing.
- A port another program holds, on loopback or on every address, is waited
  for, never taken: while it waits `serve` only connects to the port, binding
  nothing, and its listener's bind, its one bind, comes only once the port has
  refused connections at four looks in a row, a second apart, so a listener
  the desktop app restarts binds it first.
- It holds the listener's standard input, so the listener ends with it on any
  signal.
- It installs no job and starts no carrier.
- Nothing it writes names a device or a secret.

**Accepted.**

- It runs for as long as the user's service manager keeps it, with no window
  to show that a device may reach the machine.
- A request already running stops at its first step once the listener has seen
  the change, within 100 milliseconds and one look of the record, as on a Mac,
  and one the listener's end cuts short within the second is not saved.
- An app that opens in the instant `serve`'s listener binds, three seconds
  after the app's listener went, may lose its bind to it.
- A port bound but not listened on is not seen: `serve`'s listener binds
  beside it where the system allows that, and otherwise fails its bind, and
  `serve` ends with exit 3, for its service manager to start it again.
- An app that opens while `serve` holds the port finds it held.
- Whoever can write machine state there can add a device, as on a Mac.

Rules: [`cli.md` §1](../spec/cli.md#1-verbs),
[decision 54](decisions.md#54-cores-elsewhere),
[decision 40](decisions.md#40-devices)

#### T45. Devices managed at a terminal

`artidir device` adds, changes, or renews a device at a machine's terminal:
the command reaches past `devices.*`, writes over a change made meanwhile,
leaves a device behind that was asked for with apps it was refused, or leaves
its secret where others read it.

**Control.**

- It is the shell only of a helper it starts and whose input it owns, by the
  rule that already makes the shell, and the only methods it can name are
  `devices.get`, `devices.add`, `devices.renew`, and `devices.set`.
- Each `devices.set` carries the revision it read, so a change made meanwhile
  is `conflict` and nothing is retried but the removal below, which reads the
  record again before each of three tries.
- A device whose apps are refused is removed again, over the record read
  again, and its secret never printed.
- The secret is printed once, on standard output, by `add` and `renew` alone,
  never in an error, a list, or on standard error, and the record keeps only
  its digest.
- The pairing link is made from what the record says and reads no interface.

**Accepted.**

- Whoever can run it can already write the record by hand.
- The secret stays in the terminal's scrollback, or wherever its output was
  sent, as on the Mac's screen.
- On a Mac whose app runs the listener, a change this command makes does not
  restart it. The listener sees the change as T40 says, within 100
  milliseconds and one look of the record. From then the connection of a
  device it removed or changed runs nothing more and hears no notification,
  and a running request stops at its first step and is answered. The
  connection ends, or is cut, within `GuestRequestMaxSecs` of that, though the
  system may still deliver what it had already taken to send.
- The listener sees a change by the record's size, modification time, inode,
  and change time, and every write of artidir's replaces the file, so a new
  inode tells it, except where a file system gives a freed inode at once to
  the next file: two writes of the same size, in the same tick of the system's
  clock as the write the listener last read, the second given back the inode
  of the file it read, which the first freed, leave the stamp as it was;
  neither that nor a program that writes the record in place and keeps its
  size, in that same tick, is seen until the record changes again, and `serve`
  also reads the whole record each second and compares what it says, so a
  change it sees so ends the listener and every connection with it.

Rules: [`cli.md` §1](../spec/cli.md#1-verbs),
[`api.md` §1](../spec/api.md#1-transport-neutral-envelope),
[decision 54](decisions.md#54-cores-elsewhere)

#### T80. A window that shows another machine

A window that shows another machine is turned on the user: the address runs a
command here, a host in the middle answers for that machine, `ssh` carries a
port, an agent, or a password with it, text from there moves what is around
it, or a click, a link, or a Ref meant for one machine acts on the other.

**Control.**

- Only the user adds a machine, in the window.
- Its address is one argument after `--`, refused when it begins with `-` or
  holds a space, a control character, or one that hides or reorders text.
- The command is one fixed text with nothing of the user's in it.
- `ssh` is the system's, asks nothing, takes no new or changed host key, and
  forwards no port, agent, display, or credential, whatever the user's
  settings say.
- What `ssh` says is private in the system log and shown with such characters
  written out.
- Each core has a session, guests, and a window model of its own, replaced
  whole at a switch.
- What acts on this machine is off, links open here, and a prompt copied for
  an agent names the machine its Refs are on.

**Accepted.**

- The user's own `ssh` settings still choose the way there — a proxy, whose
  host they may leave unchecked, and environment variables to send.
- A machine the user added is trusted with what its window shows, as its own
  window is there, and whoever runs as its user answers as it.

Rules:
[`api.md` §1.1](../spec/api.md#11-a-core-on-another-machine),
[decision 54](decisions.md#54-cores-elsewhere)

### The command, the Mac app, and releases

#### T21. A link from outside artidir

Another program or a web page opens `artidir://open/<ref>`.

**Control.**

- Opening grants nothing and behaves as a click in the sidebar.
- Only Refs in available sources open.
- Native paths and other URL forms are refused.
- Consent sheets appear as usual.

Rules: [`cli.md` §5](../spec/cli.md#5-opening-in-the-desktop-app)

#### T30. Text that drives the terminal

A file's name or a guest's report drives the terminal through the CLI's text
output: an escape sequence sets its title or clears the screen, a line break
forges a line of the report, a bidirectional override reorders what follows,
words spelled in tags hide after a visible one.

**Control.**

- Text output writes control and line-separator characters and every
  default-ignorable code point in names and guest-written text as escapes, but
  for a selector, a joiner, or a flag's tags where it means something: after a
  character with emoji variation sequences, a virama, or a letter that joins,
  inside an emoji sequence, or in one of the three flags Unicode recommends,
  each judged by the characters around it that the rule keeps.
- One shared rule for every verb, with tables made from Unicode's data that
  the windows run too.
- `--json` keeps the exact text inside JSON strings.

Rules: [`cli.md` §2](../spec/cli.md#2-reports)

#### T36. Installing the command

Installing the command-line tool replaces a file the user relies on, or raises
artidir's privileges.

**Control.**

- Only on the user's click, in a sheet that shows the link first.
- The link is made without replacing anything, or replaces only a link to the
  tool of another copy of the app, after checking that nothing changed since
  the sheet showed it.
- No password is asked: where the user cannot write, the sheet shows the
  command for Terminal and writes nothing.

Rules: [`cli.md` §4](../spec/cli.md#4-distribution)

#### T37. A development build that ships

A development or smoke build ships, or a test build answers the user's links
or opens their data.

**Control.**

- A release refuses the placeholder identifier and everything under it and
  registers only `artidir`.
- A build made for the smoke scripts has its own identifier and scheme,
  carries its scratch state and workspace in `LSEnvironment`, without which
  the scripts refuse it, and is unregistered and removed afterwards.
- The app answers only the scheme its own bundle declares.

Rules: [`cli.md` §5](../spec/cli.md#5-opening-in-the-desktop-app)

#### T41. Reading the skill at launch

What the desktop reads of the skill where agents read it as it starts, with no
action of the user's, reaches past it: it follows a link of someone else's,
reads a file of the user's, waits on a pipe, or loads a file of any size.

**Control.**

- It reads only the marker of what is artidir's in the two places Install
  Agent Skill… installs in: it follows no link but one whose text names the
  skill in an app's bundle, and a copy's folder and every marker are opened as
  themselves.
- A name that is no regular file is no marker, and is not waited on.
- The read stops at `SettingsMaxBytes`.
- Nothing is written and nothing leaves the Mac.
- The window says only which place holds a skill from another version, or a
  link whose app is gone.

Rules: [`cli.md` §4](../spec/cli.md#4-distribution),
[decision 43](decisions.md#43-releases)

#### T78. An update that is not the project's

An update that is not the project's is installed: a feed or an archive changed
on the site or on the way, another app's feed, an older release offered as
new, or an installer package.

**Control.**

- The feed and each archive are signed with the project's EdDSA key, whose
  public half is in the bundle.
- The feed names the app it is for and is refused when its signature fails.
- The archive is checked before it is opened.
- An installer package is refused.
- The build number of what is offered must be above the installed one's, and
  the release's own step refuses a number that is not above the last.
- The feed's address is the bundle's, never the preferences'.

**Accepted.**

- Whoever holds the private key and the site can ship code to every copy;
  whoever holds the owner's Developer ID and the site for 20 days can too, the
  way back from a lost key.
- A feed left as it was looks like no news.

Rules: [`cli.md` §4](../spec/cli.md#4-distribution)

#### T79. What an update check tells

A check for updates tells who the user is, or is made without their word.

**Control.**

- Only a release carries a feed, so no other build asks.
- No request leaves before the user answers, and No schedules none.
- The request goes to one address with no parameter, over HTTPS, names
  `artidir` alone, and carries a fixed language and no version, system
  profile, or cookie, since the app accepts none.
- Release notes are text inside the feed, so nothing else is fetched and no
  web page is loaded.

**Accepted.**

- The server sees the network address and the time, as of any request.

Rules: [`cli.md` §4](../spec/cli.md#4-distribution),
[`releases.md`](releases.md#what-a-request-carries)

#### T81. Text in the system's notifications

A file's text reaches the system's notifications, floods them, or imitates
artidir there.

**Control.**

- The window writes the notice, in artidir's name alone, and no page posts
  one.
- It names the app or the agent and gives the item's title or the agent's
  state, each cut to one line, as text with hidden characters taken out.
- What comes within ten seconds is one notice with a count.
- Off until the user turns them on.

**Accepted.**

- Who may write the app's waiting file, a page of the app that runs or an
  agent, words the title.
- macOS may show a notice's text on a locked screen, as its own settings say.

Rules: [`window.md`](window.md#what-waits-for-the-user)

#### T86. The line that installs on Linux

The line that installs artidir on Linux puts something else there: a download
changed or cut short on the way, or an archive that is not the release's.

**Control.**

- The user runs it, and nothing of artidir's runs it or asks for a newer
  release.
- The script and all it fetches come over HTTPS, and where `curl` fetches for
  it, a redirect must too.
- It does nothing before its last line, so half a script runs nothing.
- An archive that does not match its digest leaves the programs there as they
  were.
- It runs as the user, asks for no password, and writes in `~/.local/bin`
  alone.

**Accepted.**

- The script, the digest, and the archive come from one address, and nothing
  is signed, so whoever holds `releases.artidir.com` ships code to whoever
  runs the line.

Rules: [`cli.md` §4](../spec/cli.md#4-distribution),
[`releases.md`](releases.md#a-release-for-linux)

### Residual risks

Residual risks, accepted ([decision 15](decisions.md#15-file-identity)): a
hard link inside a scope to a file outside it looks like any other file; a
writer that is not artidir can land inside the bounded window of
[`refs-and-storage.md` §5.1](../spec/refs-and-storage.md#51-replace); `flock`
may be a no-op on some network filesystems. The guest container relies on
private WebKit controls ([decision 14](decisions.md#14-the-mac-shell)); a macOS
update can change them, and then the launch self-check keeps guests from
running until artidir is updated, or until the user says to go on. On that
word alone, what an app reads can leave over the channel the question named.

## 4. Review checklist for a change

- Does any new code path touch the filesystem outside `core/fsroot`?
- Does a new check compare names as strings where the filesystem compares objects (symlinks, case, normalization)?
- Does any new RPC method lack an `op` and principal list in `api.v1.json`?
- Can any payload now carry a native path?
- Does the change add a sandbox token, a CSP source, or a host injection?
- Does the change alter a guest container's configuration: a message handler, a content world, a URL scheme, a navigation rule, or a data store?
- Does a guest or MCP client gain a write target outside an app's `data/`, a folder the user let the app write in, a create-only folder, or the non-data files of an app agents may change?
- Does any MCP tool description, or any result a model sees, now carry artifact text or user data by default?
- Does the change let the `mcp` principal read something by default, or give an app's view network in an MCP Apps host?
- Does a `device`, or a guest a device opened, gain an op, a method, a host, or a bound folder that its record on the Mac does not give it?
- Can a principal now propose where its set or command line does not let it, read a proposal that is not its own, or pass a proposal as a write, a create, or a delete?
- Is every new cap in `limits.md` and `base/limits` (or, for `artidir-keys`, `keys/src/limits.rs`)?
- Does `artidir-query` allow a statement something new, take a file another way, or trust more of one than its rows?
- Does `artidir-keys` gain a variable it reads, a program it starts, a header or path a caller can set, or a place a key's text can reach?
- Does the Mac app make a request beyond its feed and the archive the feed names, or say more in one than `artidir`?
- Is there a conformance case for the new rule?
