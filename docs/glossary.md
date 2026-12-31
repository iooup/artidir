# Glossary

| Term | Meaning |
|---|---|
| **artidir** | This product: the core, its hosts, and the desktop application. Written in lowercase and in full, never `arti`, which is the format's word; a Swift type and the site's wordmark write `Artidir`. |
| **Arti v2** | The portable format: folders, apps as folders with `app.html` and `data/`, an optional `arti.json` with `"arti": 2`. |
| **Artifact** | Any file or folder inside a mounted source. |
| **Artifacts folder** | `main:artifacts`: single files made to be kept, a folder in it for each project. An ordinary folder the window draws by its place ([decision 36](decisions.md#36-apps-and-files)). |
| **App** | A folder that contains `app.html` (or its manifest's `entry`); one instance with one working set. It reads its folder, and each folder the user bound to it, and writes its `data/`, and those folders where the user agreed to that as well. |
| **Guest** | Workspace HTML running in a sandboxed frame: an app entry or a standalone page. |
| **Guest instance** | One running guest with its own capability, rendered in its own guest container; destroyed on close or contract change. |
| **Guest container** | The `WKWebView` that holds one guest instance: a trusted guest-host page with the guest in a sandboxed `srcdoc` iframe. |
| **Host** | A program that exposes the core: the desktop, the CLI, the MCP host, and the device listener. |
| **Shell** | The desktop host's trusted native UI. |
| **Core helper** | The `artidir core --stdio` process the desktop app runs; the app's only way into the core. |
| **Source** | A mounted root directory with an id; `main` is the workspace. |
| **Workspace** | The source `main`: `~/ArtidirSpace` unless the user chose another folder. New apps are created in its `apps/` folder. |
| **Pinned app** | An app outside `main:apps` that the user keeps in the sidebar rail; a machine-local choice. |
| **Group** | Apps the user put together in the sidebar's grid, by dragging one onto another or from a tile's menu, opened in a popover, or on Home over the desk. It arranges the rail only — kept as `layout` in `state.json` — moves nothing on disk, and is not a folder. |
| **Overview** | A page of the window over the tab shown, from the button at the sidebar's foot or Go › Overview: the apps and files open in the window as pictures, a running app as a still of itself, to show one or close it. |
| **Brief** | The first section of an app's `README.md`, shown in its inspector: what the app is for, for the user and its agents. It is shown, never read as an instruction. |
| **What is new** | A dot on an app's tile while a file its agents fill was written after the user last saw the app, by another than the user, and no window shows it. Home's toolbar counts the apps that hold any. |
| **Notebook** | The template for documents that grow: its brief, then its files in `data/` by day, newest first, each Markdown file read in the app, and notes the person adds from inside it. |
| **Ref** | `<sourceId>:<rel>`, the identity of an artifact. |
| **Rel** | A portable relative path inside a source. |
| **Manifest** | An optional `arti.json` file: how an app is shown, its `schemas`, and what it asks the user for, such as a network host or a folder; in a folder that is no app, an agent's card. It grants nothing ([`spec/format.md` §3](../spec/format.md#3-manifest-optional)). |
| **Ignored manifest** | An invalid manifest: the folder behaves as if it had none, and an app becomes read-only. |
| **`data/`** | The folder inside an app where the app, and agents allowed to edit it, may write. |
| **Contract** | What a guest may do: its entry, its `data/` and whether it is writable, its schemas, its consented network hosts, the folders bound to its requests, which it reads, and writes in where the user agreed, and the databases it queries. |
| **Consent** | The user's recorded acceptance, per machine, of the network hosts an app requests. It applies in the desktop host; apps have no network in MCP Apps hosts. A folder, another program's database, or a key an app asks for is given by a binding instead. |
| **Binding** | The user's choice of the one folder, database file, or key that answers a request an app's manifest makes by name (`folders`, `databases`, `keys`): a machine-local record, held for the app's folder, that the user can change or take back. It never holds a native path or a key's text, and never travels with a copied folder. In MCP Apps hosts such a request is never granted ([`spec/capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes)). |
| **Agents settings** | The machine-local record (`agents.json`) of what agents may reach and do, nothing by default: read the whole workspace or only the apps and folders the user shows them, edit an app's data, change an app's code, create apps, create files in chosen folders. |
| **Agent card** | A folder's `arti.json` with an `agent` member — `fills`, `expect`, `where`, `runner`, `uses` — by which a script, a coding agent, a scheduled routine, or a provider's product that writes files in apps describes itself; by default in the workspace's `agents/<name>/`. The folder stays a folder. A card is untrusted text and grants nothing; on an app it is inert ([`spec/format.md` §3.1](../spec/format.md#31-agent-cards), [decision 33](decisions.md#33-agents-and-their-cards)). |
| **Fills** | The Refs of the files or folders an agent writes, as its card names them, each alone or with an `expect` of its own: a claim shown to the user, never reach. |
| **Expect** | A card's ISO 8601 duration: the longest the agent lets pass between its writes to each fill; a fill may have its own. Without any, the agent works on request. |
| **Agent state** | What `catalog.agents` computes for a card from disk, the first that holds: Invalid data, Last run failed, Not seen yet, On request, On time, or Late (`invalid_data`, `failed`, `not_seen`, `on_request`, `on_time`, `late`); Late when any fill is past the `expect` that holds it. Who wrote last is information, never a state ([`spec/api.md` §3](../spec/api.md#3-methods)). |
| **Agents section** | The desktop's place for agents, a page of the window reached from the sidebar's Agents card and Go › Agents: every agent once, on a line of a list, those that need the user first; a menu narrows them to one app's agents. An app's own toolbar shows the agents that fill it. It runs, schedules, and edits no agent; a change is a prompt the user copies to the agent (Copy Prompt). Not the Agents settings. |
| **Run record** | One file an agent's runner creates in `runs/` beside its card after each run: when it started and ended, whether it succeeded, failed, or stopped part way, and what it did ([`spec/format.md` §3.2](../spec/format.md#32-run-records)). artidir reads the newest and writes none. |
| **Tile line** | One line, and one count, of what an app holds now, which its manifest's `tile` names in a JSON file in its `data/` by two JSON Pointers. `catalog.apps` gives them, so a window shows them where it shows the app. Untrusted text that fails nothing when it cannot be read ([`spec/format.md` §3.4](../spec/format.md#34-the-tile)). |
| **Drawing** | The picture an app's manifest holds for its icon: a few parts, each an SVG path and how it is lit, any of them by a value of what the app holds. The agent that makes the app designs it to say what the app is for; a window draws it on glass in the app's accent ([`spec/format.md` §3.10](../spec/format.md#310-the-drawing), [decision 58](decisions.md#58-app-icons)). |
| **Shape of an icon** | One of eight charts an app's icon may be drawn as when the app has no drawing: a name its manifest's `tile` gives, with the values a JSON file in its `data/` holds. An app with neither has its `icon`'s glyph ([`spec/format.md` §3.4](../spec/format.md#34-the-tile)). |
| **Outbox** | The folder in an app's `data/`, named by its manifest's `outbox`, where the page creates one file for each thing the user asks of the app's agents: a message, a run, an answer. Each file is created once and never replaced. artidir carries out none; a program the user runs does ([`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits)). |
| **Receipt** | What became of one outbox file, by its id: `pending`, `done`, `failed`, `refused`, `expired`, or `unknown`. Whoever carries out the outbox keeps them in one file. |
| **Waiting file** | The file in an app's `data/`, named by its manifest's `waiting`, that lists what the app's agents wait for from the user. The user's answer is an outbox file of kind `answer` that holds the item's digest, so what changed after they looked is not answered by what they saw. |
| **Shape of a file** | One of the format's three schemas — an outbox file, the receipts file, the waiting file — that a write to the file an app's manifest names for it must satisfy, beside the app's own schema. |
| **History** | The machine-local undo store: the previous bytes of every file replaced or deleted through artidir, the versions it held of an app's own files, every app entry artidir rendered, and who changed what. |
| **Revision** | `sha256:<hex>` of a file's exact bytes. |
| **Principal** | Who is calling: `shell`, `guest`, `cli`, `mcp`, or `device`. |
| **Capability** | A principal's grants and operations; checked by `policy.Check`. |
| **Invalidation** | A notification that something changed and must be re-read; never content authority. |
| **Bridge v2** | The guest protocol: MCP Apps dialect plus the artidir extension. |
| **Kit** | `@artidir/client`, which every host injects into every guest as `window.artidir` (also built as an ES module for an app made with a bundler, and published to no registry), and the optional house style for guests. |
| **Single-file entry** | An `app.html` that carries its own scripts, styles, and assets: hand-written, from a template, or built by the author's own bundler. artidir does not bundle ([decision 22](decisions.md#22-rust)). |
| **Conformance corpus** | Executable cases in `conformance/` that pin the spec. |
| **Producer** | An external program that writes files artidir reads. |
| **Declared name (`by`)** | The name a `cli` or `mcp` writer gives itself — `artidir put --by`, or an MCP client's `clientInfo.name` — which history keeps with its writes, cleaned and bounded. It is shown as declared and grants nothing ([`spec/refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history)). |
| **Ledger, projection** | A producer's own database, such as SQLite, is its ledger: the records it keeps and queries. An app may read one, in its own `data/` or where the user chose ([decision 61](decisions.md#61-databases-an-app-reads)). A projection is a file the producer computes from the ledger and writes into an app's `data/`, shaped for the app's views. artidir writes in neither; the ledger's keeping is the producer's own ([decision 34](decisions.md#34-outside-writers)). |
| **Door** | One of three ways a writer other than the shell enters the core's store path: the bridge, MCP, or the CLI (`put`, `delete`, `take`, `settle`). A write through a door gets the policy check, the data checks, the base-revision guard, and history; a write straight to disk gets none of them ([decision 34](decisions.md#34-outside-writers)). |
