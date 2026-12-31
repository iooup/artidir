# Decisions

What was decided, why, and what was rejected, a few lines each. The
contracts are in [`spec/`](../spec/README.md): where an entry and a spec
differ, the spec wins.

- **What gets an entry**: a choice that is hard to undo (authority, the app
  format, what is stored, a dependency), or one people will ask about again.
- **An entry says what holds now** in one sentence, then why, then what was
  rejected. Its rules, linked at its end, hold the details. When a decision
  changes, edit its entry; when it no longer holds, delete it.
- **A rule that binds goes in its spec**, never here alone.
- **A new entry takes the next number**, and no number is used twice. Code
  and documents cite an entry as "decision 40".

## 2. Layers

`spec/` holds the contracts, the core owns every rule, and a host (the
desktop app, the command, the MCP server) says who is asking and shows the
answer.

**Why.** Rules kept in one app's windows would be built again for each new
host.

**Rejected.** Bindings for each method: every host would repeat the checks.
gRPC or Connect: a second protocol beside the JSON-RPC that MCP and the
guest bridge need.

Rules: [`ARCHITECTURE.md` §4](../ARCHITECTURE.md#4-core-modules-and-dependency-rules),
[`ARCHITECTURE.md` §9](../ARCHITECTURE.md#9-hosts),
[`spec/conformance.md` §1](../spec/conformance.md#1-levels)

## 3. Revisions

A revision is the SHA-256 of a file's exact bytes: every reader may see it,
and a replace names the one it started from.

**Why.** It works on any storage and over any transport.

**Rejected.** A token made of metadata, such as inode and time: object
stores have no stable inode, and a stateless server cannot hold a token for
each client.

Rules: [`spec/refs-and-storage.md` §4](../spec/refs-and-storage.md#4-reads-and-revisions),
[`spec/refs-and-storage.md` §5.1](../spec/refs-and-storage.md#51-replace)

## 4. One policy check

Every call carries a capability, who calls and what they were granted; one
pure function checks it, nothing else grants, and a refusal reveals nothing
the caller could not read.

**Why.** A check tied to a window does not travel: a web request or a
command has none.

**Rejected.** A check in each transport: its cost grows with every host.
Tokens handed to guests: a guest must hold nothing it could replay.

Rules: [`spec/capabilities.md` §1](../spec/capabilities.md#1-model),
[`spec/api.md` §5](../spec/api.md#5-errors)

## 5. Protocols

The core's API is JSON-RPC 2.0, and an app's page talks to its host in the
MCP Apps dialect, with a small extension.

**Why.** One `app.html` runs in the desktop app and in any MCP Apps host
that `artidir mcp` serves, and a request's id ties each save to its answer.

**Rejected.** A guest protocol of artidir's own, with a shim for MCP later:
two guest protocols to keep for good.

Rules: [`spec/api.md` §1](../spec/api.md#1-transport-neutral-envelope),
[`spec/bridge.md`](../spec/bridge.md)

## 6. Guest pages

An app is one self-contained HTML file, in a sandboxed frame with an opaque
origin and no network but the hosts the user consented to; WebAssembly and
workers add no reach, so they are allowed, a form's `submit` reaches the
page, and a file the page gives the user to keep goes through the system's
save panel.

**Why.** The page cannot reach the shell, and one file runs in every host.

**Rejected.** A bundler in the command: the author's own does it. Scripts
from consented hosts: they would hold the app's authority. `allow-downloads`
on the frame: it loosens the rule against navigation.

Rules: [`spec/rendering.md` §1](../spec/rendering.md#1-guest-container),
[`spec/rendering.md` §2](../spec/rendering.md#2-host-injections)

## 7. Data schemas

An app may map files in its `data/` to JSON Schemas kept outside `data/`: a
write that breaks its schema is refused, a read never is, and while a schema
is missing or invalid its files are read-only.

**Why.** Agents learn the shape of the data without reading HTML, and a bad
write cannot corrupt an app.

**Rejected.** Any JSON while the schema is missing: bad data would pass
unseen. The same validator for the API's params: theirs tells a bad Ref
apart.

Rules: [`spec/format.md` §8](../spec/format.md#8-data-schemas),
[§7](../spec/format.md#7-validation)

## 8. Preferences

The user's look is a file in the workspace; mounts, pins, consents, and
history stay on the machine and never travel.

**Why.** Settings hidden in an app's private folder cannot be versioned,
synced, or edited with other tools.

**Rejected.** A notice that preferences changed: nothing would listen for
it, and a change on disk shows at the next start.

Rules: [`spec/refs-and-storage.md` §6](../spec/refs-and-storage.md#6-preferences-and-machine-state)

## 11. Refused

Each is often asked for and would change what artidir is.

| Refused | Why | Instead | What would open it |
|---|---|---|---|
| Account system | Mounting is consent; nothing needs identity | Share the folder; each person mounts a copy | A hosted product, apart from this one |
| Sync protocol, CRDT documents | CRDT files are not ordinary files | git, iCloud Drive, or Syncthing | Not in the core; a tool may |
| Job runner, scheduler, background mode | One lifecycle owner; producers are outside programs | `launchd`, cron, or a cloud routine, with `artidir put` ([decision 34](#34-outside-writers)) | Never in the core. `artidir serve` runs no job ([decision 54](#54-cores-elsewhere)) |
| Embedded agent | Agents come from outside | Any vendor's agent, through the command or `artidir mcp` | Never in the core |
| Network from the core or desktop | No producer, telemetry, or fetches | An outside program writes files; an app asks for hosts ([decision 18](#18-apps)) | A named feature with its own decision and consent. Allowed today: keys ([decision 53](#53-keys)), the user's SSH ([decision 54](#54-cores-elsewhere)), updates ([decision 59](#59-mac-app-updates)) |
| Native code plugins | Capabilities cannot bound one | An app, or an outside tool ([decision 34](#34-outside-writers)) | Never |
| Rich-text Markdown editor | It rewrites or hides the file's text | Read and Edit | Daily use shows Edit blocks real work |
| Multi-file transaction or rename | Cannot be atomic across writers | Guard each write, the file that names the others last; rename in the Finder or git | A platform primitive that makes it honest |
| Separate preview server | It drifts from the real sandbox | Open the app after `artidir check` | Never |
| Theme gallery, marketplace | Apps own their look; the shell has one. A listing would vouch for apps nobody here checked | Templates, the house style, a copied folder | Users asking for distribution. Allowed today: the project's own apps, on the site ([decision 60](#60-the-apps-on-the-site)) |
| Guest frame with `allow-same-origin` | Storage is lost at close; workers escape the page's policy ([decision 29](#29-app-origin)) | State in `data/` | Never |
| Database an app writes, or the core keeps anything in | Files are the truth; schemas, MCP, and history cannot handle one | An app reads a database a program fills ([decision 61](#61-databases-an-app-reads)), or the program writes projections into `data/` ([decision 34](#34-outside-writers)) | A daily tool that must write in one, and that files cannot serve |

The plain-text editor is Read and Edit, every mark showing; an editor that
hides the marks is the refused one.

Rules: [`ARCHITECTURE.md` §13](../ARCHITECTURE.md#13-deliberately-absent)

## 12. The MCP host

`artidir mcp` gives AI clients the user's files and apps as tools, and opens
an app inside a chat, all under one capability bounded by the user's grants.

**Why.** It adds no authority of its own, and a chat shows the same app
files.

**Rejected.** Each view under its own app's rights, as on the Mac: a chat's
host does not say which view calls.

Rules: [`spec/mcp.md` §2](../spec/mcp.md#2-grants),
[§6](../spec/mcp.md#6-security),
[§1](../spec/mcp.md#1-transports)

## 14. The Mac shell

The desktop app is native Swift, not sandboxed: the core is a helper
process, each guest has its own web view, and controls in WebKit, most of
them private, close the channels CSP misses. When a macOS update takes a
private control away, no app runs until the user, told which channel is
open, says to go on without it. Another platform needs its own app.

**Why.** A guest that hangs or is taken over harms only itself. A control
that artidir does not own can go with any update, and the user's own tools
should not go with it.

**Rejected.** A web shell: a looping guest would freeze it. Lockdown Mode:
it leaves preconnect open. The core linked in: its crash ends the app. Going
on without asking: an app could send away what it reads, unseen. Going on
without the rule list, which is public: only a mistake of artidir's own
would explain it.

Rules: [`spec/rendering.md` §1](../spec/rendering.md#1-guest-container),
[§2.1](../spec/rendering.md#21-channels-csp-does-not-close),
[`ARCHITECTURE.md` §9](../ARCHITECTURE.md#9-hosts)

## 15. File identity

Authority is judged on the object opened, not on the name asked for: what
denies matches every spelling of a name, what allows matches only as
written, and one bounded walk lists a tree. Of the files a cloud drive
keeps, only the one a person or an agent opens is brought to the machine.

**Why.** The filesystem compares objects, not strings: a link, or `Private`
for `private`, would slip past a rule.

**Rejected.** Bounds set by each walk: one is easily left without any.
Fetching whatever is read: thumbnails would fetch folders.

Rules: [`spec/capabilities.md` §2](../spec/capabilities.md#2-check),
[`spec/refs-and-storage.md` §3](../spec/refs-and-storage.md#3-secure-resolution),
[`ARCHITECTURE.md` §4](../ARCHITECTURE.md#4-core-modules-and-dependency-rules),
[`spec/refs-and-storage.md` §5.1](../spec/refs-and-storage.md#51-replace)

## 18. Apps

An app is a folder with `app.html` that reads its own folder, writes only in
its `data/`, and reaches nothing else but the hosts, folders
([decision 38](#38-app-folders)), databases
([decision 61](#61-databases-an-app-reads)), or list of what waits
([decision 47](#47-what-waits)) the user grants; its manifest is optional and
grants nothing.

**Why.** An agent makes an app from one file, inside a boundary small enough
to test.

**Rejected.** A format of many concepts: hard to learn and secure. A pattern
with `{a,b}`: two keys say the same. Granted hosts in MCP Apps hosts: an app
there could send out anything agents may read.

Rules: [`spec/format.md` §2](../spec/format.md#2-what-an-app-may-do),
[§4](../spec/format.md#4-network),
[§6](../spec/format.md#6-patterns),
[`spec/capabilities.md` §4](../spec/capabilities.md#4-app-contracts),
[`spec/capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[`spec/format.md` §7](../spec/format.md#7-validation)

## 20. Agent workflow

An agent the user allows can create an app, which joins its grants, and read
an app's errors; every replace and delete can be undone, so apps and agents
may delete files in `data/`.

**Why.** An agent could not see its app fail, and a bad write had no remedy
but git.

**Rejected.** A button that opens a coding agent: the user asks theirs
outside artidir. One limit for all of history: a busy agent would use up
every app's undo.

Rules: [`spec/mcp.md` §2](../spec/mcp.md#2-grants),
[`spec/refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history),
[§9](../spec/refs-and-storage.md#9-diagnostics)

## 22. Rust

The core, the command, and the MCP server are Rust; the core is synchronous,
the Mac app runs it as a helper, an iOS app links it, and artidir does not
bundle apps. On macOS one stream watches each source, and a path is judged
by what it holds.

**Why.** Compile-time guarantees, no garbage collector, and a core an app
can link.

**Rejected.** Go, for quicker builds: the reasons above count for more. The
`notify` crate on iOS: it names the wrong file. Trusting FSEvents' flags:
they repeat earlier changes.

Rules: [`ARCHITECTURE.md` §4](../ARCHITECTURE.md#4-core-modules-and-dependency-rules),
[`spec/events.md` §1](../spec/events.md#1-what-is-watched),
[`docs/dependencies.md`](dependencies.md),
[`spec/api.md` §1](../spec/api.md#1-transport-neutral-envelope),
[`hosts/channel/README.md`](../hosts/channel/README.md)

## 23. What agents see

Agents read nothing until the user shows it: the whole workspace, a folder,
or an app. No grant expires.

**Why.** What an agent reads goes to a model the user does not run.

**Rejected.** Reading open by default: a user who hid a journal would
believe it hidden while agents still read it. Network for apps in a chat:
one could send out anything agents may read. Grants that expire: more code,
tests, and explanation, for a need not yet seen.

Rules: [`spec/mcp.md` §2](../spec/mcp.md#2-grants),
[§4](../spec/mcp.md#4-mcp-apps-resources),
[`ROADMAP.md`](../ROADMAP.md#evidence-gated)

## 24. Agents change apps

An agent changes an app's code under a grant apart from the one for its
data, and never widens what the app may do; artidir keeps the pages it
opened and each app's own files, so an edit on disk can be undone.

**Why.** Otherwise "add a streak counter" makes a second app and leaves the
data in the first.

**Rejected.** Keeping the whole app folder: it may hold a secret.

Rules: [`spec/mcp.md` §3](../spec/mcp.md#3-tools),
[`spec/refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history)

## 25. Guest client

Every host puts the client, `window.artidir`, into an app's page before any
of the page's code runs, so no app carries a copy, and `artidir check` warns
about code that fails in the sandbox.

**Why.** A fix to the client reaches every app, and an agent writes an app
without rebuilding the MCP Apps handshake.

**Rejected.** A copy of the client in each app: copies drift, and a fix
never reaches the apps that exist.

Rules: [`spec/rendering.md` §2](../spec/rendering.md#2-host-injections),
[`spec/bridge.md` §8](../spec/bridge.md#8-the-guest-client),
[`spec/format.md` §7](../spec/format.md#7-validation),
[`kit/README.md`](../kit/README.md#changing-the-client)

## 28. The window

A native Mac window: the apps of `main:apps/` and those the user pins as
tiles in the sidebar, folders below them, and what is open beside them;
arranging apps moves nothing on disk. While artidir runs, it can tell the
user, in its own name, of what waits for them and of an agent that needs
them; an app's reminders are an `.ics` file in its `data/`.

**Why.** It answers where every app is, which changed since the user last
looked, and why an agent failed. Someone who asks an agent for something
goes on with other work until it is done.

**Rejected.** A tile for every app on disk: a mounted code folder would
flood the sidebar. Groups as folders: the apps agents write to would move. A
dock in every view: it would cover an app's content. A notification of each
app's own, or a menu bar item: the user has one place to look. A notice
while artidir is closed: it has no background mode.

Rules: [`window.md`](window.md)

## 29. App origin

Nothing beside an app's entry loads, and its origin stays opaque; serving
the app's folder at an address of its own works, as measured in the real
guest container, and waits for evidence.

**Why.** Such an app would run in the desktop app alone: MCP Apps hosts
render only the entry. No tool in use needs it yet.

**Rejected.** The same address with `allow-same-origin`: storage would work
until the app closes and then be gone, and workers would follow their own
response's policy, not the page's.

Rules: [`spec/rendering.md` §5](../spec/rendering.md#5-per-app-origin),
[`ROADMAP.md`](../ROADMAP.md#evidence-gated)

## 30. HTTP for MCP

The MCP host serves HTTP with `hyper`, on loopback, behind a gate of its own
that checks the `Host`, the `Origin`, and a bearer token before the SDK
reads a byte.

**Why.** The SDK has no HTTP server, and any local program can send to the
port.

**Rejected.** `axum`: one path and one service need no router. A server
written here: we would own the parsing of what any program sends.

Rules: [`spec/mcp.md` §1](../spec/mcp.md#1-transports),
[`dependencies.md`](dependencies.md)

## 33. Agents and their cards

An agent that fills an app describes itself in a card, a folder's
`arti.json`, which grants nothing; artidir shows how it stands, the skill
makes one from its templates, and the core, the `artidir` binary, and the
window start, schedule, and edit no agent.

**Why.** One place shows the agents behind every app. Finding them unasked
means reading outside mounted folders or using the network.

**Rejected.** The app names who fills it: one agent may fill several apps.
Templates in the binary: other tools' releases would outdate them.

Rules: [`spec/format.md` §3.1](../spec/format.md#31-agent-cards),
[`spec/format.md` §3.2](../spec/format.md#32-run-records),
[`spec/api.md` §3](../spec/api.md#3-methods),
[`window.md`](window.md#the-agents-section)

## 34. Outside writers

An outside program writes through a door (the bridge, MCP, or the CLI),
where the write is checked and history keeps what it replaced; a new door
needs its own decision, and a remote store stays outside the core. A
database is filled by a program alone: artidir writes nothing in one, and an
app only reads it ([decision 61](#61-databases-an-app-reads)).

**Why.** Otherwise each integration invents its own mechanism.

**Rejected.** A database an app's page writes: no schema checks it, and
history would copy it whole at each save.

Rules: [`ARCHITECTURE.md` §2](../ARCHITECTURE.md#2-system-context)

## 35. The name

The product is `artidir`, in lowercase and in full, and the format keeps
names of its own: `arti.json`, `arti.v2`, and the `arti_*` tools.

**Why.** It reads as "arti directory", a folder of artifacts. The format
stays apart because another host may implement it.

**Rejected.** `arti` alone: it is the crate and the binary of Tor's Rust
implementation.

Rules: [`glossary.md`](glossary.md),
[`docs/releases.md`](releases.md#what-a-release-needs)

## 36. Apps and files

What has a face is an app, with a brief and a mark for what is new;
everything else is a file in a folder, and an app's template and `app.html`,
not a field, make it a tool, a dashboard, or a notebook. A single file made
to be kept goes in `main:artifacts`, an ordinary folder the window knows by
its place, as it knows `main:apps`; a folder in it is a project.

**Why.** An app's folder already holds a whole piece of work: its page, its
data, and its brief. Files that agents make in many projects need one place
to be found in, on every device that reads the workspace.

**Rejected.** A second noun for a larger piece of work: it would scatter
what one folder holds. A `type` field: it would sort apps into kinds the
window draws apart. An index of the artifacts, or a field that names a
file's project: the folder says it, and an index drifts from the disk.

Rules: [`window.md`](window.md#the-library),
[the sidebar](window.md#the-sidebar),
[the Artifacts folder](window.md#the-artifacts-folder),
[the inspector](window.md#the-inspector)

## 37. Use report

`artidir usage` reports use from what the machine already keeps, the days
each app was shown, on the user's own calendar, and the changes in history:
it names apps and writers, never content, and nothing leaves the machine.

**Why.** The user sees which apps are in daily use and who writes in them,
with nothing to count by hand.

**Rejected.** Telemetry: it sends what the user does to someone else. Days
recorded by the core: it has no calendar, and UTC days split the user's
evening.

Rules: [`spec/cli.md` §2.3](../spec/cli.md#23-the-usage-report),
[`spec/refs-and-storage.md` §6](../spec/refs-and-storage.md#6-preferences-and-machine-state)

## 38. App folders

A manifest asks for folders by name, and the user binds each: the app reads
it, may have a file there opened, and never learns where it is. It writes
there only where its manifest asked to and the user agreed to that as well,
under the rules of whichever app holds the file, and history keeps what each
write replaced.

**Why.** An app over a folder of notes, or over other apps' data, needs no
script to copy it, nor an agent to put back what the user changed there.

**Rejected.** Paths in the manifest: no author knows them. The whole
computer at once: it cannot be shown for what it is. Writing on the yes to
reading: the user agreed to less. Writing another app's page, its manifest,
or what it asks of its agents: the app would act as the other one, or as the
user.

Rules: [`spec/format.md` §3.3](../spec/format.md#33-folders),
[`spec/capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[`spec/bridge.md` §4](../spec/bridge.md#4-tools)

## 40. Devices

A phone reaches the Mac's core through a listener on loopback, over a
private network the user runs; each device has a secret, reads the
workspace, and past that holds only what the user gave it. The listener
ends TLS with a key of the machine's own, whose fingerprint the pairing
link carries, and the phone trusts that key alone.

**Why.** The phone uses the Mac's own files, with no cloud. The link is
already how the two meet, so it can carry whom to trust, over any carrier,
with nothing more for the user to set up.

**Rejected.** A certificate of the carrier's, ended by its forwarder: the
user would turn it on in an account, and the Mac's name would be public.
TLS in the Mac app: a machine with no window would have none. `rustls` on
`aws-lc-rs`, for a post-quantum key exchange: a large C library to build,
for a connection already inside a private network; `rustls` calls its
smaller provider, `ring`, deprecated for the want of it. The phone as an
MCP client: its pages would lose their own app's rules. Listening past loopback: anything there could reach it. A
lockout after wrong secrets: it would shut out the user.

Rules: [`spec/api.md` §1](../spec/api.md#1-transport-neutral-envelope),
[`spec/capabilities.md`](../spec/capabilities.md#3-principals-and-minting),
[`security.md`](security.md#3-threats-and-controls),
[`ARCHITECTURE.md` §1](../ARCHITECTURE.md#1-purpose-and-invariants)

## 42. Repositories

This repository is upstream, and each window has its own, which pins one
revision of this one; what a window needs of the core is changed here first.

**Why.** No one machine can check every window, and a window beside the core
would become the undeclared reference for the others.

**Rejected.** One repository for all: with a Linux window, no machine runs
its whole gate. The site in a repository of its own: its build reads the
specs, the examples, the templates, the kit, and the skill, and any machine
checks it here; apart, it would show a mistake only when its pin moved. Look
again when the site on `main` describes what no release has and building it
from the release's tag does not help, when someone works on the site alone,
or when its checks slow work on the core.

Rules: [`AGENTS.md`](../AGENTS.md#boundaries-that-must-stay-visible),
[`docs/README.md`](README.md),
[`site/README.md`](site/README.md)

## 43. Releases

A signed release of the Mac app comes as a disk image or a Homebrew cask,
the app updates itself ([decision 59](#59-mac-app-updates)), and the agent
skill is a link into the app, so it follows each update. On Linux one line
installs the programs, and the same line updates them. Both come from
`releases.artidir.com`.

**Why.** People get it as they get other tools, and agents read a skill that
matches theirs. A name of the project's own outlives whoever serves the
files.

**Rejected.** The Mac App Store: what the app installs outside itself was
never tried there. A copy of the skill: updates leave it behind. An archive
alone for the Mac: an app opened where it was unpacked may never update. An
`artidir update`: the core makes no request. A package for each
distribution, until someone who uses one asks. The Git host's releases: the
address in every copy would be another's.

Rules: [`docs/releases.md`](releases.md),
[`spec/cli.md` §4](../spec/cli.md#4-distribution)

## 44. License

Every file here is under MIT or Apache-2.0, at the choice of whoever uses
it, and the copyright line names the artidir authors, not a person or a
company.

**Why.** Apache-2.0 gives a patent grant, MIT fits projects under version 2
of the GPL, and anyone may build a window, a producer, or a server on the
core.

**Rejected.** A source-available license: others would treat the core as
closed. The GPL or AGPL: fewer would embed it.

Rules: [`README.md`](../README.md#license)

## 46. Tile and outbox

An app's manifest may name three things in its `data/`: a tile, one line and
one count of what it holds now; an outbox, one file for each thing the user
asks of the app's agents; and a list of what those agents wait for.

**Why.** Any window can show these without knowing the app.

**Rejected.** One file that the page and the agent both rewrite: their saves
race.

Rules: [`spec/format.md` §3.4](../spec/format.md#34-the-tile),
[§3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits),
[`spec/cli.md` §2.4](../spec/cli.md#24-taking-and-settling-an-outbox)

## 47. What waits

The core gathers what the apps' agents wait for into one list that any
window answers, each answer named by its item and digest, so one question
gets one; an app may say that only a window answers, and the user may give
the list to an app's page to read.

**Why.** Each window would repeat the same steps, and one would get them
wrong.

**Rejected.** Random ids: two windows' answers would both land. A bridge
tool that answers: in a chat, the model could call it.

Rules: [`spec/api.md` §3](../spec/api.md#3-methods),
[`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits),
[`spec/capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[§1](../spec/capabilities.md#1-model)

## 48. Taking an outbox

`artidir take` gives an agent the oldest outbox file nobody has taken, and
`artidir settle` records what became of it: no file is taken twice, and a
run that stopped ends `unknown`, never retried.

**Why.** Rules left to each agent go untested, and a mistake runs a command
twice.

**Rejected.** One verb that takes, runs, and settles: artidir would be a
job runner ([decision 11](#11-refused)).

Rules: [`spec/cli.md` §2.4](../spec/cli.md#24-taking-and-settling-an-outbox),
[`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits),
[`run/README.md`](../run/README.md#what-starts-a-run)

## 49. History and undo

A write may name its run, and the user undoes a run in one call, each file
by its own guarded write; a kept revision can be read before it is restored,
and an app opens as it was at a moment.

**Why.** History holds what a run replaced, but not which writes were one
run.

**Rejected.** One transaction: a folder on disk has none to give. Guessing
runs from the gaps between writes: a guess would pass for a fact. Undo for
agents: putting the past back is the user's act. A copy at each run: history
holds every byte.

Rules: [`spec/refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history),
[`spec/bridge.md` §9](../spec/bridge.md#9-a-guest-of-the-past)

## 50. Named agents and proposals

Beside the grants all agents share, the user may keep a set for each agent
they name, where `edit` and `code` may be `"propose"`: the agent's write
changes no file and waits for the user to accept or reject it.

**Why.** One set gives every agent the same files, and a write grant is all
or nothing.

**Rejected.** Proposals as files in `data/`: every page and sync would carry
what may never be accepted. A secret for each agent: its name on the command
line is as much the user's word. Accepting by rule: the user accepts.

Rules: [`spec/mcp.md` §2](../spec/mcp.md#2-grants),
[`spec/refs-and-storage.md` §10](../spec/refs-and-storage.md#10-proposals)

## 51. The companion

`artidir-run`, a program apart from the core that ships beside the `artidir`
command, starts the agents the user enabled on this machine. It runs a copy
it keeps: of the folder as it was enabled, so a changed folder starts nothing
until enabled again, or, for an agent enabled with `--follow`, of the folder
as it is now.

**Why.** One command installs an agent, on a Mac or Linux. By default,
whoever may write the workspace cannot change what a start runs; an agent
its author still changes can follow its folder, by the author's choice.

**Rejected.** The `artidir` binary or the window starting agents: the core
runs no jobs, and the window only shows. A system schedule per agent:
nothing checks what runs. Following by default: a change from anywhere would
run as the user, unasked.

Rules: [`run/README.md`](../run/README.md),
[`ARCHITECTURE.md` §3](../ARCHITECTURE.md#3-containers)

## 52. Sending between apps

An app's manifest says that it takes text, and in which folder; a page
offers text, and the window's own Send button shows the user all of it and,
on their click, creates one text file there.

**Why.** The user carries things between apps without copying, and neither
app needs a grant over the other.

**Rejected.** A page that sends by itself: the user would not have agreed. A
sender named in the file: any writer could claim one.

Rules: [`spec/format.md` §3.8](../spec/format.md#38-what-an-app-takes),
[`spec/api.md` §3](../spec/api.md#3-methods),
[`spec/bridge.md` §5](../spec/bridge.md#5-artidir-extensions)

## 53. Keys

With `artidir-keys`, a program apart from the core, the user binds a key in
the system's keychain to one host; it sends the request through the system's
`curl` and returns the answer, never the key, to an agent's script or to an
app the user bound the key to, and an app's grants hold for its folder
alone.

**Why.** Every agent and sync tool of a workspace reads a key kept in it.

**Rejected.** The key in a run's environment: a model can print it. An
HTTP library linked in: a large tree to audit.

Rules: [`keys/README.md`](../keys/README.md#send),
[`spec/format.md` §3.9](../spec/format.md#39-keys),
[`spec/capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[`ARCHITECTURE.md` §3](../ARCHITECTURE.md#3-containers)

## 54. Cores elsewhere

`artidir serve` serves devices from a machine with no desktop app, and
`artidir device` manages them there; a device restores and undoes where it
may write. A desktop window shows such a core, or another Mac's, in place of
this one, through the user's own `ssh`: one core a window, the other's files
saved there and never copied. The window keeps the list of them itself, a
name and a destination each.

**Why.** An agent that works at night, and a phone away from home, should
not wait for a Mac to be open. A person with two Macs reads both from the
one in front of them.

**Rejected.** The Mac as a device of the server: half a window, with no
mount, delete, or consent. A port beyond loopback, or accounts of our own:
the user's `ssh` and private network already do that work. The files of two
machines in one sidebar: the same Ref names a file on each. The list in the
core's machine state: a core that knew of others would be asked to reach
them.

Rules: [`spec/cli.md` §1](../spec/cli.md#1-verbs),
[`spec/refs-and-storage.md` §8](../spec/refs-and-storage.md#8-history),
[`server.md`](server.md),
[`spec/api.md` §1.1](../spec/api.md#11-a-core-on-another-machine)

## 55. Web storage

A page that uses `localStorage` runs unchanged, each key a file in its app's
`data/storage/`, given to the page as it opens; `artidir adopt` makes a lone
page an app, and `check` names the libraries a page loads from the network.

**Why.** Models write tools this way, and the browser's own storage dies
with its container ([decision 29](#29-app-origin)).

**Rejected.** One file for the whole store: two writers would conflict on
every change. Reading values after load: the page would save its empty state
over the user's.

Rules: [`spec/format.md` §3.7](../spec/format.md#37-web-storage),
[`spec/rendering.md` §2](../spec/rendering.md#2-host-injections),
[`spec/cli.md` §1](../spec/cli.md#1-verbs),
[`spec/format.md` §7](../spec/format.md#7-validation)

## 56. Shared crates

Two crates hold code that decides no authority, for the core and the
programs apart from it ([decision 51](#51-the-companion),
[decision 53](#53-keys), [decision 61](#61-databases-an-app-reads)):
`artidir-base`, which reaches no file, program, network, or environment, and
`artidir-fs`, which opens files and which only the core and `artidir-run`
link.

**Why.** Authority lives in a process, not in shared code, and copies drift
apart.

**Rejected.** Companions linking the core: its authority comes along. One
crate with a feature: Cargo would build it into `artidir-keys` too.

Rules: [`ARCHITECTURE.md` §4](../ARCHITECTURE.md#4-core-modules-and-dependency-rules),
[`docs/dependencies.md`](dependencies.md)

## 57. Sources never overlap

No source's folder is, lies in, or holds another's, or artidir's machine
state, judged by the folders held open: a mount that would overlap, or whose
place cannot be told, is refused, and a table that finds an overlap keeps
the earlier source, the later staying listed with its records.

**Why.** A file with two Refs has two sets of grants, and one allows what
the other keeps back. A source over machine state would let an agent write
its own grants.

**Rejected.** Judging by path alone, or by inode alone: each misses what the
other finds. Refusing the whole table: one stale entry would take all away.
Clearing the later one's records: the user would lose what they gave.

Rules: [`spec/refs-and-storage.md` §1](../spec/refs-and-storage.md#1-sources),
[`docs/security.md` §3](security.md#3-threats-and-controls)

## 58. App icons

The agent that makes an app designs its icon: SVG paths in the manifest,
which a window draws on glass in its accent.

**Why.** With 64 glyphs alone, apps of one subject look alike.

**Rejected.** An image or SVG file: each has its own style, and an SVG
brings scripts.

Rules: [`spec/format.md` §3.10](../spec/format.md#310-the-drawing),
[§3.4](../spec/format.md#34-the-tile), [`window.md`](window.md#an-apps-icon)

## 59. Mac app updates

A release of the Mac app updates itself with Sparkle once the user agrees,
and sends no request before that; a check tells nothing of the user or the
Mac.

**Why.** People without Homebrew learn of a release, above all when macOS
stops guests.

**Rejected.** An updater of its own: a mistake there costs most. A check
before the question: no consent. The key alone: its loss strands every copy.

Rules: [`docs/releases.md`](releases.md),
[`spec/cli.md` §4](../spec/cli.md#4-distribution),
[`docs/security.md` §3](security.md#3-threats-and-controls)

## 60. The apps on the site

The site shows the apps artidir ships, and a few small apps of the site's
own, one of prices and three on artivaults' page, and no others: each runs
in the page as a guest, over a copy of its sample that is gone when the page
closes. The folder of an app artidir ships is served as a ZIP. artidir
itself fetches none of them.

**Why.** Someone sees an app work before they get artidir. An example the
user deleted is never seeded again, and their agent can bring it back.

**Rejected.** Apps made by others: each needs a review and an owner
([decision 11](#11-refused)). A link that installs one: the window would
fetch and run what a page names. Each app at an address of its own: the
site's policy would have to allow frames, and a frame written by the page
needs nothing allowed.

Rules: [`site/README.md`](site/README.md#the-apps-in-the-gallery)

## 61. Databases an app reads

A manifest names the SQLite databases its page reads: one in the app's own
`data/`, with nothing to ask, or another program's, once the user chooses
the file. The page runs one read-only statement at a time, each in a process
of `artidir-query`, a program apart, and never learns where a chosen file
is.

**Why.** A page over many records reads what its view shows, and the program
that keeps them writes no second copy for it. A fault in SQLite, or a
statement that would not end, takes down one short process and not the
core's.

**Rejected.** A question for a database in the app's own folder: the app
reads that folder already. SQLite linked into the core: C code that reads a
file others write would run where every source is open. A path in the
manifest for another program's: no author knows it, and a path never goes on
the wire. Reading a copy of the file: one made while its program commits may
be torn. A database server: it is a service an app asks for
([decision 53](#53-keys)).

Rules: [`spec/format.md` §3.11](../spec/format.md#311-databases),
[`spec/bridge.md` §4](../spec/bridge.md#4-tools),
[`spec/capabilities.md` §5](../spec/capabilities.md#5-consent-revocation-and-contract-changes),
[`query/README.md`](../query/README.md)
