# Rendering

This file owns how the desktop host turns files into pixels safely: the guest
container, CSP, what the host injects, the channels CSP does not close,
appearance tokens, built-in viewers, previews, and Markdown. Decisions:
[6. Guest pages](../docs/decisions.md#6-guest-pages),
[14. The Mac shell](../docs/decisions.md#14-the-mac-shell).

## 1. Guest container

Every workspace HTML document that runs scripts — app entries and
standalone `.html` files opened as pages — renders in a **guest container**:
one `WKWebView` that the desktop host creates for one guest instance and
destroys with it.

- WebKit gives each unrelated web view its own web content process. A guest
  that hangs or crashes affects only its own container; the shell and other
  guests keep running, and the shell offers Reload.
- The container uses a non-persistent website data store, refuses to open new
  windows, and has no script message handler in the page content world. The
  host's handler lives in a private content world and is injected into the
  main frame only ([`bridge.md` §1](bridge.md#1-transport)).
- Its navigation delegate allows the initial load of the guest-host page and
  frames without a URL inside it: the guest's `about:srcdoc` frame and the
  `about:srcdoc` or `about:blank` frames a guest nests, which inherit its
  sandbox and policy and get their own opaque origins. Every other navigation
  of any frame is cancelled. External links reach the user only
  through `ui/open-link` ([`bridge.md` §6](bridge.md#6-other-mcp-apps-requests-in-the-desktop-host)).
- The container first loads the **guest-host page** from
  `artidir-host://guest/<id>`, where `<id>` is the container's own (a warm
  container has one before any guest instance exists), served by the host's
  URL scheme handler
  with a `Content-Security-Policy` response header that is **the guest's own
  policy** (§2 item 1), consented hosts included. WebKit applies a page's
  policy to its `srcdoc` frame too, so a stricter page policy would stop every
  guest script (measured in WebKit);
  the page itself runs no page script.
- The page's markup is empty. A user script in the host's private content
  world, main frame only, does its three jobs: it mounts the guest frame, it
  relays messages between the frame and the host, and it tells the host
  when the frame has loaded the guest's page, which it sees from outside the
  frame as the frame's first `load` (a still waits for it, §7).
- The guest frame:

  ```html
  <iframe
    sandbox="allow-scripts"
    referrerpolicy="no-referrer"
    allow=""
    srcdoc="…">
  </iframe>
  ```

- No `allow-same-origin`, no `allow-popups`, no `allow-forms`, no
  `allow-top-navigation`, no `allow-modals`. The guest's origin is opaque. It
  has no cookies, none of the browser's own storage, no service worker, and
  no access to the guest-host page or the shell. The `localStorage` and
  `sessionStorage` a page sees are the storage layer's (§2 item 4), whose
  keys are files in its app's `data/`
  ([decision 55](../docs/decisions.md#55-web-storage)).
- `frame-src 'none'` in the guest-host page blocks every navigation of the
  guest frame, including navigations the guest starts itself; an
  `about:srcdoc` document is exempt from `frame-src`, so it still loads.
- The `srcdoc` document is the entry file's bytes (bounded by `ReadMaxBytes`)
  with the injections of §2. `guest.open` returns it with the CSP, the
  guest client, and, for an entry that uses them, the storage, download, and
  database layers already placed; the desktop host adds the token `<style>` directly after
  the CSP. It runs nothing whose CSP is not the first thing
  where the core places it, or is not the policy the page serves.
- Guests MUST NOT be mounted at any origin the shell or the guest-host page
  uses, or through any URL the host serves.
- **Keys.** WebKit hands a key equivalent to the page first and to the menus
  only if the page leaves it alone, so the container gives the menus' own
  shortcuts — the shell's, New Window among them, and the system's
  app-wide Quit, Hide, Hide Others, Minimize, Settings, and Enter Full
  Screen — to the
  menus before the guest sees them: no guest can keep ⌘W or ⌘Q from the
  user. Every other key, editing keys included, reaches the guest first, so
  an app's own shortcuts and its editor's undo work. So
  does Save (⌘S), which saves only a document the shell shows (§6), and so
  does ⌘E, which switches that document between Read and Edit, and in an
  app's tab opens in Edit the file of a bound folder the app says it shows
  ([`bridge.md` §5](bridge.md#5-artidir-extensions)): a menu takes
  a disabled item's key all the same, so giving it to the menus first would
  take an app's own Save.
- **Forms.** A form's `submit` event reaches the page, from the user's
  press, from Return, and from `requestSubmit()`, and a `method="dialog"`
  form closes its dialog, whose `close` event fires. A submission that no
  handler stops goes nowhere, whatever its method and target (§2.1). Level
  B pins all but Return (B-013, B-028)
  ([decision 6](../docs/decisions.md#6-guest-pages)).
- `navigator.clipboard.writeText` works; guests SHOULD still offer a
  fallback.
- **Files the user picks.** The container shows the native open panel for a
  guest's `<input type="file">`, and accepts files dropped on the guest, only
  on the user's action: WebKit's own transient activation, and the host's
  check that the request comes from a guest frame within 5 seconds of the
  user's last click or key in that guest. The guest receives the bytes and
  names of what the user picked — the pick is the consent — and never a
  path; folders are not offered, and a drag that carries a folder is
  refused whole.
- **Files the user keeps.** The container shows the native save panel for a
  file the guest made and handed over with `ui/download-file`
  ([`bridge.md` §6](bridge.md#6-other-mcp-apps-requests-in-the-desktop-host)),
  under the same check of the user's last click or key as the open panel,
  and once for each: a guest that asks again waits for the next. The panel
  offers the guest's name for the file and shows its extension; the place,
  the final name, and replacing a file there are the user's. The host
  writes the bytes where they chose, marks the file as one from elsewhere,
  as a browser marks a download, so the system asks before it runs one,
  and tells the guest only whether the file was kept. A place inside a
  mounted folder is written as any program's save there is: history notes
  it as a change from outside. The frame's own downloads stay refused like
  every navigation, so nothing at an address is ever fetched to be kept;
  the download layer (§2 item 5) turns a link of the page's into the
  request. Level B pins it (B-029)
  ([decision 6](../docs/decisions.md#6-guest-pages)).
- **A warm container.** The desktop host SHOULD keep one container ready —
  created, guest-host page loaded, no guest — so an app opens within the
  first-paint budget ([`ARCHITECTURE.md` §10](../ARCHITECTURE.md#10-performance-budgets)).
  Its page serves the policy of a guest without consented hosts, so it
  takes only such a guest; a guest with consented hosts gets a new
  container whose page serves its policy. A container never serves a
  second guest, and none runs one before the launch self-check (§2.1)
  lets guests run.

## 2. Host injections

The desktop host injects exactly six things ahead of guest content, the
fourth only into an entry that uses web storage, and the fifth and sixth
only into one that names `download` and `database`:

1. A CSP `<meta http-equiv="Content-Security-Policy">`:

   ```text
   default-src 'none';
   script-src 'unsafe-inline' 'wasm-unsafe-eval';
   worker-src blob:;
   style-src 'unsafe-inline';
   img-src data: blob:;           (and the consented hosts, below)
   font-src data:;
   media-src data: blob:;
   connect-src 'none';            (or the consented hosts, below)
   frame-src 'none';
   object-src 'none';
   base-uri 'none';
   form-action 'none'
   ```

   For an app with network consent
   ([`format.md` §4](format.md#4-network)), `connect-src` lists
   `https://<host> wss://<host>` for each consented host instead of
   `'none'`, and `img-src` adds `https://<host>` for each. Nothing else in
   the policy changes. A guest of the past
   ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)) has no
   consented host: its `connect-src` is `'none'`, and it shows no image
   from the network.

   A page may run WebAssembly, and a worker made from text it holds (a
   `blob:` URL). Such a worker takes the page's policy with it, so it
   reaches the consented hosts and nothing else, and it has no way to the
   bridge but through its page. A string still never becomes code: `eval`
   and `new Function` fail in both. Level B pins it (B-019, B-027)
   ([decision 6](../docs/decisions.md#6-guest-pages)).

   `core/guest` places it before any guest byte that can execute: directly
   after a leading `<!doctype …>` if the document starts with one, otherwise
   at the very beginning. Placing it after guest content would let that
   content run before the policy applies.

2. A `<style>` block that defines the appearance tokens (§3): each value
   that differs by appearance as `light-dark()`, under `color-scheme: light
   dark`, so the guest follows its web view's appearance — the app's theme —
   as it changes.

3. The guest client: `@artidir/client` ([`bridge.md` §8](bridge.md#8-the-guest-client)),
   a classic `<script>` that defines `window.artidir` and opens its session
   with the host on first use, so an app that brings its own client does not
   meet a second handshake — the reporter's one exception follows
   ([decision 25](../docs/decisions.md#25-guest-client)).
   `core/guest` places it after the CSP and before any guest byte that can
   execute, with the host kind and the limits it needs written into it. It
   carries the reporter: it listens for `error`, `unhandledrejection`, and
   `securitypolicyviolation`, wraps `console.error`, and posts each as
   `notifications/artidir/log` to its parent — so an author or a coding agent
   can see why an app fails, even one that fails while loading
   ([decision 20](../docs/decisions.md#20-agent-workflow)). It runs in the guest's
   realm: a guest can silence or imitate it, so what it sends is
   diagnostics, never authority.

4. The storage layer: `kit/dist/artidir-storage.js`, a classic `<script>`
   that defines `localStorage` and `sessionStorage` on the guest's window
   in place of the browser's, which throw in an opaque origin
   ([decision 55](../docs/decisions.md#55-web-storage)).
   `core/guest` places it directly after the client, and only into an
   entry that names `localStorage` or `sessionStorage`, found by text as
   `check`'s scan finds a name ([`format.md` §7](format.md#7-validation)):
   a name in a comment counts. Written into it are the key files of the
   app's `data/storage/` as they were when the entry was composed — each
   one's rel, exact text, revision, and time of last change — read under
   both the caller's capability and the instance's own, and whether the
   folder could be read at all; the limits `StorageMaxBytes`,
   `StorageMaxKeys`, and `SegmentMaxBytes`; and whether the guest is a
   lone page. No value can close the element: `<`, U+2028, and U+2029 are
   written as JSON escapes. `localStorage` keeps each key as a file
   there ([`format.md` §3.7](format.md#37-web-storage)) and saves behind
   through the client; `sessionStorage` keeps its keys in memory. Like
   the client, it runs in the guest's realm and grants nothing: every save
   is a tool call the core checks against the instance's contract.

5. The download layer: `kit/dist/artidir-download.js`, a classic `<script>`
   that `core/guest` places after the storage layer, and only into an entry whose text holds
   `download`. A click on an `<a download>` whose URL is a `blob:` the page
   made or a `data:` one, by the user or by the page, in the page or never
   put in it, becomes `ui/download-file` with those bytes and the link's
   name, where the host lists `artidir/download`; elsewhere, and when the
   host answers with an error, such as `too_large`, it says so with
   `console.error`. An `isError` result says nothing there: the user
   cancelled or had not just acted, or the window told them of a write that
   failed. A link to an address is left to the frame, which refuses it. It grants nothing: the user's action, the panel, and the
   place are the host's to check (§1).

6. The database layer: `kit/dist/artidir-database.js`, a classic `<script>`
   that `core/guest` places last, and only into an entry whose text holds
   `database`. It adds `artidir.database(name)` to the client
   ([`bridge.md` §8](bridge.md#8-the-guest-client)), and grants nothing:
   the core checks each query against the instance's contract.

`artidir mcp` injects the client, and the storage and database layers for
an entry that uses them, into the resource it serves, taken from `app.entry`
([`mcp.md` §4](mcp.md#4-mcp-apps-resources)); the MCP Apps host builds the
CSP and sends the tokens itself. It injects no download layer: what a
chat's host does with a page's download is that host's. That host drops
notifications it does not handle, so there the reporter calls `arti_log`
([`bridge.md` §4](bridge.md#4-tools)) through the view's session with the
host ([decision 24](../docs/decisions.md#24-agents-change-apps)). Its requests
carry string ids prefixed `artidir-log-`, so they never collide with the app's
own client. It sends through the session it sees the host open — a
`ui/initialize` result reaches every listener in the frame — and opens one
itself only when none opened within `ReporterConnectMs` of load while
entries wait, typically for an app that failed while loading. Once it has
seen another client's session, it never initializes.

### 2.1 Channels CSP does not close

In WebKit, four channels escape a guest's CSP. The desktop host MUST close
each one, in every web view that shows workspace content — a guest
container's and a script-free one's (§7, §8) — and level B has a probe for
each ([`conformance.md` §1](conformance.md#1-levels)):

| Channel | Why CSP misses it | How the host closes it |
|---|---|---|
| Navigation of the guest frame (`location = …`, `<meta http-equiv="refresh">`, a link click, form submission, `target=_top`) | A document's own CSP does not govern its own navigations | The sandbox, the guest-host page's `frame-src 'none'`, and the container's navigation delegate (§1) |
| WebRTC (`RTCPeerConnection`) | ICE and STUN traffic is not checked against `connect-src`, so a STUN host name or TURN user name can carry data | WebRTC is unavailable in every frame of the container: the private WebKit preference `_setPeerConnectionEnabled:` is off |
| Preconnect and prefetch hints (`<link rel="preconnect">`, `rel="prefetch"`, speculation rules) | WebKit opens the connection without consulting CSP | The WebKit features `LinkPreconnect`, `LinkPreconnectEarlyHintsEnabled`, `LinkPrefetchEnabled`, and `SpeculationRulesPrefetchEnabled` are off, through the private `_setEnabled:forFeature:` |
| DNS prefetch (`<link rel="dns-prefetch">`, `http:` or `https:`) | WebKit resolves the name without consulting CSP, in any frame, whatever its origin. On macOS 27 the private preference `_setDNSPrefetchingEnabled:` is a stub that ignores what is set, and no WebKit feature governs the hint | A content rule list blocks every load of the `ping` resource type: WebKit asks a page's content rule lists, as of a ping, whether to prefetch a name, and resolves none they block. Fetch, WebSocket, and `sendBeacon` are not pings, so consented hosts stay reachable. The preference stays pinned off for the macOS versions it still governs |

A guest that probes any channel must observe failure, and the probe must not
reach the network. The controls, the content rule list aside, are private
WebKit API, because Lockdown Mode, the one public control, closes WebRTC
but not preconnect
([decision 14](../docs/decisions.md#14-the-mac-shell)). A web view that
shows workspace content starts without one of them only on the user's word
(below), and loads nothing until the rule list has compiled and is in
place.

Once per launch, before the first guest runs, the desktop host runs a
**self-check** (`GuestSelfCheck`): WebKit must report every control off; the
content rule list must compile and be in place in the check's container
before its page loads; in a
guest container, `RTCPeerConnection` must be unavailable in the guest frame
and in a `srcdoc` frame it nests (an `about:blank` child is unreachable
anyway); and a preconnect hint in the check guest must not open a connection
to a loopback listener. Nothing leaves the machine. DNS prefetch is checked
in structure alone at launch: whether a hint resolves shows only in the
system's log, which the tests read (level B's B-018).

What a failed check means, after a system update, for example, depends on
what failed.

- **The content rule list** does not compile or is not in place: no guest
  runs, and the shell says why. The user is asked nothing.
- **A private control** is missing, does not report itself off, or its probe
  finds the channel open: no guest runs until the user answers (B-030,
  B-031). The check goes on without the controls WebKit lacks, so that the
  one question names every open channel. The shell names them, says that an
  app could send what it reads over them without having asked for the
  network, and offers Don't Run Apps, the default, and Run Apps Anyway.

A yes holds on this Mac, in every window, for this build of macOS and the
controls it named, which are then the only ones a web view may start
without. Another build, or another control, asks again. Settings takes the
yes back at once: the guests that run end, after the dirty-state guard. While
guests run on it, the sidebar says that a channel is open. A no holds for
the launch, unless the user goes back on it.

Frames that did not report in time are not a finding. The host runs the
check again with longer waits — 5, 15, and 30 seconds — and the shell says
the check is still running. When the last attempt cannot tell either, the
user is asked the same question, and that yes ends with the launch: it
cannot name what was not seen. Thumbnails and the viewers (§7, §8) wait for
the same check and follow the same answer.

## 3. Appearance tokens

- The host's token set **is** the MCP Apps standardized style-variable set
  (`hostContext.styles.variables`); artidir adds no parallel names. The MCP Apps
  2026-01-26 specification defines these 76 keys, in this order, which
  `kit/tokens.css` defines as fallbacks; a host may send any subset, so
  guests keep fallbacks:

```text
--color-background-primary
--color-background-secondary
--color-background-tertiary
--color-background-inverse
--color-background-ghost
--color-background-info
--color-background-danger
--color-background-success
--color-background-warning
--color-background-disabled
--color-text-primary
--color-text-secondary
--color-text-tertiary
--color-text-inverse
--color-text-info
--color-text-danger
--color-text-success
--color-text-warning
--color-text-disabled
--color-text-ghost
--color-border-primary
--color-border-secondary
--color-border-tertiary
--color-border-inverse
--color-border-ghost
--color-border-info
--color-border-danger
--color-border-success
--color-border-warning
--color-border-disabled
--color-ring-primary
--color-ring-secondary
--color-ring-inverse
--color-ring-info
--color-ring-danger
--color-ring-success
--color-ring-warning
--font-sans
--font-mono
--font-weight-normal
--font-weight-medium
--font-weight-semibold
--font-weight-bold
--font-text-xs-size
--font-text-sm-size
--font-text-md-size
--font-text-lg-size
--font-heading-xs-size
--font-heading-sm-size
--font-heading-md-size
--font-heading-lg-size
--font-heading-xl-size
--font-heading-2xl-size
--font-heading-3xl-size
--font-text-xs-line-height
--font-text-sm-line-height
--font-text-md-line-height
--font-text-lg-line-height
--font-heading-xs-line-height
--font-heading-sm-line-height
--font-heading-md-line-height
--font-heading-lg-line-height
--font-heading-xl-line-height
--font-heading-2xl-line-height
--font-heading-3xl-line-height
--border-radius-xs
--border-radius-sm
--border-radius-md
--border-radius-lg
--border-radius-xl
--border-radius-full
--border-width-regular
--shadow-hairline
--shadow-sm
--shadow-md
--shadow-lg
```

- The desktop host values them from the system's own colors in the light
  and the dark appearance, with the accent — the `accent` preference
  ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)),
  else the one the user chose for the Mac — as `--color-ring-primary`; status colors (info, danger, success, warning)
  come from a fixed palette with 4.5:1 text contrast on either background.
  The token `<style>` carries both appearances (§2 item 2); `hostContext`
  sends the values of the current one.
- The same variables are sent in `hostContext` and injected as CSS custom
  properties on `:root`, so a guest that reads either works.
- Theme changes arrive as `host-context-changed`. Appearance is not artifact
  state: it never gains a manifest field or a durable record.
- A guest owns its identity. The optional house style (`kit/style.css`) is one
  look a guest may adopt or ignore. Judge a guest on whether it follows the
  reader's appearance, not on whether it looks like the examples.

## 4. Authoring and bundling

The baseline runs **single-file** guests: the entry carries its own
scripts, styles, images, and fonts. artidir does not bundle
([decision 22](../docs/decisions.md#22-rust)); it runs any single file and
checks it:

```text
apps/tasks/
├── app.html           ← what runs: one self-contained file
├── arti.json          optional: name, icon, schemas
├── data/board.json
├── schemas/board.v1.json
└── src/               optional authoring sources; artidir ignores them
```

- **Templates** from `artidir scaffold` are working single files that use the
  injected client; most personal tools start and stay there.
- **Hand-written** single files need nothing else: the host provides
  `window.artidir` (§2). A complete app can be this small:

  ```html
  <!doctype html>
  <meta charset="utf-8">
  <button id="count">0</button>
  <script type="module">
    const file = "data/count.json";
    let n = await artidir.read(file).then((r) => r.content, () => 0);
    count.textContent = n;
    count.onclick = async () => { await artidir.save(file, n + 1); count.textContent = ++n; };
  </script>
  ```

- **A web project** builds with its own toolchain into one file — for example
  Vite with `vite-plugin-singlefile`, which the MCP Apps examples use — and
  commits the result as the entry. It may import `@artidir/client` as a
  module, which uses the injected client when a host provides one.

`artidir check` reports `entry_not_self_contained` for an entry that still
references a relative or remote URL, and warns about code that fails in the
sandbox ([`format.md` §7](format.md#7-validation)).

## 5. Per-app origin

An app is its entry file. The desktop host serves no file of an app to its
guest by URL, and nothing beside the entry loads into the guest: a `srcdoc`
guest resolves a relative URL against the guest-host page, and its policy
stops the request before it is made. The guest's origin stays
opaque, so its page keeps nothing in the browser — no storage, cookie, or
service worker (§1) — and a worker it makes leaves nothing for a later one:
where WebKit opens Cache Storage to a worker, what it holds ends with that
worker. An app made of several files ships one (§4), which
is also the only form an MCP Apps host renders
([`mcp.md` §4](mcp.md#4-mcp-apps-resources)). Level B pins these: B-023
(nothing kept in the browser), B-027 (nothing kept by a worker), and B-024
(files beside the entry never load).

The alternatives, as measured in the real guest container
([decision 29](../docs/decisions.md#29-app-origin)):

| Option | Mechanism | Outcome |
|---|---|---|
| A | The guest frame stays opaque and loads from `artidir-app://<instance>/`, which the container serves through `file.read` as the instance, with `Access-Control-Allow-Origin: null` | Works — modules, CSS, images, and fonts load; no storage; nothing outside the read scope or of another instance is served — but such an app would run in the desktop alone. Waits for evidence (`ROADMAP.md` § Evidence-gated) |
| B | The guest loads at `artidir-app://<instance>/` with `allow-same-origin`, in the container's non-persistent store | Refused: storage that works until the container closes and then is gone, and workers under their own response's policy ([decision 11](../docs/decisions.md#11-refused)) |
| C | The single-file baseline | The rule |

## 6. Built-in viewers

| File kind | Extensions | Viewer |
|---|---|---|
| markdown | `.md`, `.markdown` | Read / Edit. Read renders sanitized HTML (§8) in a web view with JavaScript disabled; Edit is a plain-text editor with no rich text, where each paragraph takes its own writing direction, code runs left to right (§8), and Markdown is set as the Read view sets it, every mark still showing |
| html | `.html`, `.htm` | A guest container as a page (scripts allowed, no bridge data) |
| image | `.png .jpg .jpeg .gif .webp .svg .avif` | Image viewer; SVG is rendered as an image in a web view with JavaScript disabled, never as live DOM |
| json | `.json` | Formatted view with a raw toggle; Edit uses the plain-text editor, and a save is digest-guarded and, for a `.json` file in an app's `data/`, checked like any write |
| text | `.txt .csv .log .js .ts .jsx .tsx .css .go .py .yaml .yml .toml` | Monospace, ligatures off; Edit as for JSON |
| pdf | `.pdf` | Native PDF view (PDFKit) |
| other | anything else | Metadata card with Reveal in Finder |

A binary file never shows "This file is empty"; it shows its kind and size.
So does a Markdown, JSON, or text file whose bytes are not UTF-8.

The plain-text editor saves on its own once typing pauses for two seconds,
and at once on Save (⌘S) and before its tab, its window, or the app
closes, with nothing to confirm. Each save names the revision the text was
read at, so a file changed on disk in between is never overwritten unseen:
the save meets `conflict`, the editor saves no more, and the viewer offers
Keep Mine — which saves the text over the file as it is now, or creates it
again when it was removed — and Reload, which takes the file as it is on
disk. While a document is shown its file is watched: a change reloads it
when it holds no unsaved edits and marks it "changed on disk" when it does
([`events.md` §4](events.md#4-consumers)). Edits that could not save stay
with the document — one per file, however many windows show it — until the
user keeps or reloads them, and the dirty-state guard asks about them alone,
beside guests ([`bridge.md` §7](bridge.md#7-lifecycle)), with Discard and
Cancel. In the Read view a task's
checkbox toggles its own line: a digest-guarded write when the document
holds no other edit, an edit like any other when it does. Focus shows the
text alone, in a narrower measure.

The Read view sets the text in a measure of its own size: 48 of its em,
about a hundred letters a line, and 30 in Focus, where the text is a size
up and a line holds 65 to 80, at every text size. A table or fenced code
takes more when it needs it, to 58 em (34 in Focus), as far past each
edge of the text; a
table wider still keeps its words whole and scrolls in its own box, and
the page never scrolls sideways. A document that runs right to left (§8)
is set a pixel larger, with a line height of 1.85 in place of 1.6: Arabic
sets smaller than Latin at one size and carries its marks above and below
the line.

Edit › Find (⌘F, with Find Next, Find Previous, and Use Selection for
Find) searches the document shown: in the plain-text editor its own find
bar, with Replace while the text is edited; in the Read view a find bar of
the shell's over WebKit's own search, which runs no page script and selects
what it finds. Like Save, Find's keys reach a guest first, and
the items apply only while a text document is shown. In the Markdown
editor, Return in a list item starts the next one — the same marker, the
next number, an unticked box for a task — and on an item that holds
nothing ends the list; Tab nests an item under the item before it at its
level, Shift-Tab takes it out a level; and one web, mail, or `artidir://`
link pasted over words on one line makes `[words](link)`. Each is a plain
edit of the text, undone as one, and none acts in fenced or inline code.

The Markdown editor sets what it shows as the Read view does: the Read
view's text size, measure, and line height, in Focus and for a document
that runs right to left too; a heading larger
and bold by its level; strong, emphasized, and struck words bold, italic,
and struck; code, inline and fenced, in the monospaced face, inline code on
a light ground and fenced code on a ground of its own; a list item's
wrapped lines under its words; a heading's words brighter than the rest; a
link's words and a list's markers and boxes in the shell's accent; a link's
address, a quote, and a finished task's words in a quieter color; and the
marks themselves — `#`, emphasis, backticks, brackets, fences, `>`, a
table's pipes, a thematic break — still there to read and edit, dimmed.
Nothing is hidden and nothing reaches the file: colors are drawn over the
text, and sizes, faces, and paragraphs are set in the editor's own text, as
its font is, so the file holds what was typed. A line is read on its own,
and fenced code by the rule the outline and the tasks use; an edit sets its
own lines again, and the rest of the file when it changed a fence. Text
that is not Markdown is set plainly.

Read and Edit set the text on one page, in both appearances: its ground,
its ink, and the quieter colors above. The accent there, a caret and a
selection included, is lightened on a dark page and darkened on a light
one as far as it takes to read at 4.5:1 against the ground. One control,
and ⌘E, go between Edit and the view it left — Read, or JSON's Formatted or
Raw — and JSON keeps its Raw toggle while it is seen.

In the Read view, fenced code whose fence names a language the shell knows
— Swift, JavaScript, TypeScript, JSON, Python, Ruby, Go, Rust, C, C++,
Objective-C, Java, Kotlin, C#, shell, HTML and XML, CSS, SQL, YAML, TOML, and
diff — shows its keywords, strings, comments, numbers, literals, types, keys,
tags, variables, and changed lines in colors of the page's stylesheet, for
light and dark. The shell reads the code and writes spans of a fixed set of
classes into the page; no script runs. Code in any other language, or none,
shows as written.

## 7. Previews and thumbnails

- HTML thumbnails render in a web view with JavaScript disabled, a
  non-persistent store, and the §2 CSP, and are kept as snapshot images. A
  thumbnail of a page that does not follow appearance tokens may be light in
  a dark shell; that is acceptable.
- The CSP is the page's response header, as the guest-host page's is (§1),
  and the web view closes the channels of §2.1 as a guest container does: a
  preconnect hint opens a connection from a page that runs no script. So
  thumbnails wait for the launch self-check and are made only while guests
  may run. Only the page's own load navigates — a refresh, a link, or
  a frame with a URL is cancelled — and no media plays.
- The token `<style>` goes where §2 places it for a guest, so a page that
  follows the tokens follows the shell; a thumbnail is kept per appearance.
- An SVG is drawn as an `<img>` in such a page, never as live DOM; raster
  images and a PDF's first page are decoded natively, which runs no page
  code. The bytes come from `file.read`, bounded by `ReadMaxBytes`.
- A text file — Markdown, JSON, text, or another kind without a picture —
  whose listing gives it 256 KiB or less shows its first lines, read with
  `file.read` and kept only when the core returns them as UTF-8. They show
  as plain text and are never interpreted: Markdown as its source, a link
  as its words. A larger or binary file keeps its glyph. The host keeps
  them for the run, keyed as pictures are.
- The desktop host keeps thumbnails in memory for the run, keyed by the Ref
  and the size and time its listing gave, and makes one again when either
  changes.
- Previews never run guest code and never receive bridge messages.
- A host MAY show a running guest as a still of its own container's web
  view, as the desktop window's Overview does: a picture of what the guest
  shows, painted by its web content process. Taking one MUST run no script
  of the host's in the guest's frame, send the guest no message, and
  never start a guest; it is not a preview, and nothing in it runs. A
  still MUST be of the guest's page: a guest counts as running before its
  frame holds the page, and until then its container shows only the empty
  page the guest goes in. So a host takes a still once the frame has
  loaded the page (§1), and none when the page and its picture do not come
  within its bound, as for a page whose load never ends; a host that gets
  none keeps the still it had. A still stays with the host that took it:
  it is never given to a guest, the core, or anything outside that host,
  and the desktop host keeps it in memory only while the guest's tab is
  open.

## 8. Markdown safety

- Sanitize to an allowlist of elements and attributes. Remove every attribute
  that fetches passively: `src` on anything except `data:` images, `srcset`,
  `poster`, `background`, `style` with `url(`. The desktop host builds the
  HTML from the parsed Markdown, so the allowlist holds by construction: raw
  HTML in the file shows as the text it is. Colored code is spans with one of the shell's own classes.
- The Read view's navigation delegate cancels every navigation and hands the
  target to the shell: external URLs open in the default browser only on
  explicit user action; relative links to other workspace files open them in
  the shell by Ref. The shell never loads a web address into the Read view
  itself: WebKit connects to an address the app loads before the navigation
  is decided, while a click in the page does not. The Read
  view's web view is configured as a thumbnail's (§7), an SVG's too (§6): it
  is made only while the launch self-check lets guests run, with the guest
  containers' channel controls. Until then the text shows as written; when
  no guest may run the viewer says why, and an SVG is not drawn.
- Text direction: a Markdown document has one direction, which the Read
  view's page carries: right to left when more of its letters are Arabic
  or Hebrew than any other script's, else left to right. Every
  user-authored block carries its own `dir`: the document's when at least
  a third of the block's letters run that way, the other when fewer do,
  and `auto` when it holds no letter. So a quote in another script does
  not turn the paragraph it opens, a sentence in another script keeps its
  order around a word of the document's, and a date keeps the order of
  its digits. Marks, digits, and punctuation are no letters, and the
  letters of code are not counted. A list item's first paragraph takes its
  list's direction, beside its marker, and holds words that run another
  way in a `bdi` of their own. In the plain-text editor each paragraph
  keeps the direction of its first letter. The shell's
  own chrome is English and left-to-right. Code runs left to right, as in
  Xcode: fenced code, inline code, and raw HTML shown as text carry
  `dir="ltr"`; in the plain-text editor each line of fenced Markdown code
  runs left to right, and so does a file of code — JSON and
  `.js .ts .jsx .tsx .css .go .py .yaml .yml .toml` — throughout. Plain
  text, tables, and logs keep each line's own direction.
