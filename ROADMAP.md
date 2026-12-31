# Roadmap

What is built, what comes next, and the ideas that wait for evidence.
Contracts live in [`spec/`](spec/README.md) and
the decisions behind them in [`docs/decisions.md`](docs/decisions.md); this file
never specifies behavior.

## Built

| Area | What is built | Owned by |
|---|---|---|
| Storage | Refs, symlink-safe roots, digest-guarded atomic writes, history | [`spec/refs-and-storage.md`](spec/refs-and-storage.md) |
| Authority and the API | Capabilities and `policy.Check`, the JSON-RPC dispatcher, the conformance corpus at levels A, B, and C | [`spec/capabilities.md`](spec/capabilities.md), [`spec/api.md`](spec/api.md), [`spec/conformance.md`](spec/conformance.md) |
| Apps | The format, `artidir check`, `get`, `put`, and `scaffold`, the guest client, folders an app asks for and the user binds | [`spec/format.md`](spec/format.md), [`spec/cli.md`](spec/cli.md), [`kit/README.md`](kit/README.md), [decision 38](docs/decisions.md#38-app-folders) |
| Watching | Subscriptions, coalesced invalidations, generations | [`spec/events.md`](spec/events.md) |
| Rendering | Guest containers, the bridge, the built-in viewers, previews and thumbnails | [`spec/rendering.md`](spec/rendering.md), [`spec/bridge.md`](spec/bridge.md) |
| Agents | The MCP host over stdio and loopback HTTP, MCP Apps resources, grants; agent cards and their run records; the `artidir` skill, the templates, and the seeded examples | [`spec/mcp.md`](spec/mcp.md), [decision 12](docs/decisions.md#12-the-mcp-host), [decision 33](docs/decisions.md#33-agents-and-their-cards), [`.agents/skills/artidir/`](.agents/skills/artidir/SKILL.md), [`templates/README.md`](templates/README.md) |
| Devices | A device reaching the Mac's core through a loopback listener: pairing, the folders it reads, the documents it writes, the runs it undoes where it may write; on a machine with no desktop app, `artidir serve` and `artidir device` | [decision 40](docs/decisions.md#40-devices), [decision 54](docs/decisions.md#54-cores-elsewhere) |
| The site | The first page, the Mac app, the iPhone app, Linux, safety, the gallery with its apps' pages, and the guide, in English and in Arabic | [`docs/site/README.md`](docs/site/README.md) |
| Releases | The Mac app, signed and notarized, which updates itself once the user agrees, and its Homebrew cask; the programs for Linux, which one line installs and updates | [`docs/releases.md`](docs/releases.md), [decision 43](docs/decisions.md#43-releases), [decision 59](docs/decisions.md#59-mac-app-updates) |

The windows follow this repository from a repository of their own: the
Mac app and the iPhone app, each built against a commit or a release of
this core
([decision 42](docs/decisions.md#42-repositories)).

## Next

- **The first update.** The next release, built from a tag of this core.
  Left to try with it: an installed copy that offers it, installs it, and
  opens again.
- **A place that does not last.** The Mac app asks to be moved before it
  installs anything ([`spec/cli.md` §4](spec/cli.md#4-distribution)). Left to
  try with a signed release: a download opened before it is moved.
- **A Linux desktop app.** Later, for desktops such as Omarchy and Ubuntu,
  with no date. What it is built with needs a decision first
  ([decision 14](docs/decisions.md#14-the-mac-shell)). The site shows a
  concept of it (`docs/site/linux.html`).
- **Use.** Tools in daily use, agents that build and change apps, and
  MCP clients: what they find opens the items below.

## Evidence-gated

Start one of these when its trigger is observed, or when the maintainer
asks for it
([`AGENTS.md`](AGENTS.md#when-the-spec-is-silent));
until then it waits. An issue that reports a trigger is welcome.

| Item | Trigger |
|---|---|
| `arti_patch` for models (JSON Patch or Merge Patch) | Models regularly resend more than 256 KiB of one app's data, or a restore was needed because a model's save dropped content |
| Notifications from a running app | A tool in daily use whose value depends on reminders that an `.ics` file in its `data/` cannot give ([decision 28](docs/decisions.md#28-the-window)) |
| Carrying extended attributes (Finder tags, comments) and ACLs across a replace, which the temporary file and rename of [`spec/refs-and-storage.md` §5.1](spec/refs-and-storage.md#51-replace) drop | A user loses tags or other metadata on files artidir saves |
| Network for apps rendered in MCP Apps hosts | Hosts identify the view that makes a call, so a view can run under its own app's contract; or the user accepts, per app, that such an app can send anything agents can read ([decision 23](docs/decisions.md#23-what-agents-see)) |
| A page's request to any service, sent by `artidir-keys` as one with a key is: to a host the user consented to that allows no other origin, or to a port of this machine, from a device too, with time enough for a model's answer; and a key typed in the window ([decision 53](docs/decisions.md#53-keys)) | An app in daily use needs such an answer in its page while its user waits, and an agent asked through the app's outbox answers too late; or its user needs, on the phone, what its key gives on the Mac |
| Files beside an app's entry loaded at run time: the per-app origin of option A, described in [`spec/rendering.md` §5](spec/rendering.md#5-per-app-origin), row A | An app in daily use needs files beside its entry at run time and its author cannot ship one file, and such an app may run in the desktop alone, since MCP Apps hosts render the entry and nothing beside it |
| `artidir artifacts`, which lists the Artifacts folder, and `artidir artifacts add`, which puts a local file there as `file.create` does: under the project's name, never over another file, and in history with who wrote it. It widens what the command may write ([decision 36](docs/decisions.md#36-apps-and-files)) | In daily use, an agent's own copy lands under the wrong project, replaces a file, or misses the workspace |
| A video viewer in the window, up to `ReadMaxBytes` | Videos are kept in the Artifacts folder, and opening each outside artidir is a chore |
| Skills over MCP | The skills are used from a client that has no filesystem access |
| Persistent search index | Cold-start indexing or the content scan exceeds its budget on a real workspace |
| Second shell language and RTL chrome | A stated consumer for a non-English shell |
| Windows desktop host | A stated consumer on that platform, and a decision on its own native shell ([decision 14](docs/decisions.md#14-the-mac-shell)) |
| Home lists what changed since the user last looked | In daily use, a user misses a change that history shows an agent made, or goes to the inspector's history to find it |
| A passing line in an open app's tab when an agent or a script changes it | Looking at an open app, a user cannot tell that an agent or a script just changed it |
| Each window's tabs come back with the window | On days of use that `artidir usage` counts, a user reopens the same tabs by hand after quitting artidir or restarting the Mac |
| A CSV or TSV file read as a table | A tool in daily use keeps CSV in its `data/`, and its user opens those files to read them |
| An inbox on Home: a box where the user types or drops text and sends it, with `inbox.send`, to an app whose manifest names an `inbox`, beside the Send a page's offer gives ([decision 52](docs/decisions.md#52-sending-between-apps)) | Agent output lands outside the workspace, or is lost inside it, during daily use |
| Prompts to try on an empty Home | A new user starts artidir and does not know how to get a first app |
| Copy Link, and a tile dragged to an agent | A user repeatedly copies or types an app's path into an agent |
| Sources labelled Private, Synced, or Team | A user keeps a workspace in a sync tool and cannot tell its sync state, or a folder meant to be private was found synced |
| `artidir-sync`, a companion over plain Git, with any host | With the workspace in git, committing and pulling by hand is a chore in daily use, or a conflict cost data or broke a JSON file. Needs its own decision; the core and the desktop stay without network |
| An object-store backend (R2, S3) for that companion | A stated consumer who must sync without git, or files too large for git |
| Publishing a read-only one-file snapshot to a static host | A user needs to show an app to someone who does not run artidir |
| Giving an app away as a template | A user gives an app to someone who runs artidir, and copying the folder and emptying `data/` by hand is a chore or leaked their data |
| Grants that expire | A write or code grant is found still on after the task it was given for |
| `artidir check` on each push to a repository of apps | A cloud agent or a teammate pushes changes to apps in daily use |
| The skill's lift, measured by an outside tool | The skill changes, and its worked examples cannot tell whether the change helps agents or hurts them |
