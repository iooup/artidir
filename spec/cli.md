# CLI

This file owns the `artidir` command: its verbs, flags, reports, and exit codes,
and the desktop app's `artidir://` URL scheme (§5). The CLI is an offline
authoring tool, the desktop app's core helper, the launcher of the MCP host,
and, on a machine with no desktop app, the host of the device listener
(`serve`) and the way to manage devices (`device`). It never connects to a
running desktop host — `open` only hands a URL to the system — and never
mounts a source.

## 1. Verbs

| Verb | Writes | Purpose |
|---|---|---|
| `artidir version` | no | Print the version and build identity: the build number and the commit of the core's sources that the Mac app's packaging stamped into the bundle (with `-dirty` when their tree held other changes), or that the build is unpackaged. `artidir --version` prints the same line. `core.hello`, the reports, and the MCP server name the version alone |
| `artidir contract [<section>... \| --all \| --json]` | no | Print the authoring contract (`core.contract`, [`api.md` §3](api.md#3-methods)). By itself it prints what every app needs — the format, bridge, and API versions, the rules, the client, the manifest, what fails in the sandbox, checking, and the templates — and names every other section, such as `folders`, `the-apps-icon`, `icons`, and `limits`: an agent reads this first, and its tools may show it only the start of a longer print. `<section>...` prints those sections alone, each by that name or by its title. `--all` prints the whole contract, and `--json` gives it as its JSON result. |
| `artidir check <dir or ref>... [--strict] [--json] [--source id=path]...` | no | Validate manifests under each directory, project each app's contract — entry, data, schemas, network, issues — and warn about code that fails in the sandbox ([`format.md` §7](format.md#7-validation)). An app folder is self-contained, so each argument is checked on its own. An argument is a path, or a Ref of a known source, which the report names as given. With `--strict` it exits 1 on any error-severity issue, for CI and skills. |
| `artidir scaffold <template> <dest> [--name N] [--style bare\|kit] [--dry-run] [--json] [--source id=path]...` | yes, unless `--dry-run` | Create a new app from an embedded template — `blank`, `list`, `board`, `journal`, `tracker`, `dashboard`, `notebook`, `room`. Templates are working apps that use the injected client, with a `data/` folder and starter schemas, so an agent edits rather than starts from nothing. `dest` is a path or a Ref of a known source. It writes only if `dest` is absent and the folder that would hold it exists, through a staged directory and a no-replace rename, so it never overwrites anything; `--dry-run` prints the plan instead, and refuses what the run would refuse. The manifest's `name` is `--name`, or `dest`'s folder name, and the README's first heading and the page's `<title>` and `<h1 id="title">` say it too, on one line and as text. `--style bare` (default) keeps the app's own identity; `kit` adopts the house style. With `--json`, `{ reportVersion, template, dest, created, files: [{ file, bytes }] }`, `created` false for `--dry-run`. |
| `artidir adopt <page> <dest> [--name N] [--dry-run] [--json] [--source id=path]...` | yes, unless `--dry-run` | Make a lone page an app ([decision 55](../docs/decisions.md#55-web-storage)): the page's bytes become `app.html` of a new folder at `dest`, with a manifest that names the app, made as `scaffold` makes one, only where nothing is, through a staged directory and a no-replace rename; the page stays where it was. `page` is an `.html` file, a path or a Ref of a known source, read in its own folder, never through a link that leaves it, at most `CreateAppMaxBytes`; `dest` is as `scaffold`'s. The manifest's `name` is `--name`, or `dest`'s folder name. `--dry-run` prints the plan, and refuses what the run would refuse. With `--json`, `{ reportVersion, page, dest, created, files: [{ file, bytes }] }`. |
| `artidir mcp [--stdio \| --http 127.0.0.1:<port> --token-file <f>] [--source id=path]... [--read-all] [--read <ref>]... [--app <ref>]... [--allow-write [<ref>]]... [--allow-code <ref>]... [--model-writes] [--allow-create-apps] [--allow-create <folder ref>]... [--as <name>]` | via MCP only | Run the MCP host ([`mcp.md`](mcp.md)); grants come from the desktop's Agents settings unless grant flags are given, and nothing is readable without one. `--as <name>` serves as the agent with that name: its grants are its own set in the settings alone, a name the settings do not hold mints nothing, its writes carry the name as `by`, and a grant flag with it, or a name outside `^[a-z0-9][a-z0-9-]{0,63}$`, is a usage error ([`mcp.md` §2](mcp.md#2-grants)). `--http` serves Streamable HTTP at `/mcp` on a loopback address, to clients that carry the token its file holds; the file is made, readable by its owner alone, when it is absent, and a non-loopback address or a file others may read is a usage error ([`mcp.md` §1](mcp.md#1-transports)) |
| `artidir get <file or ref> [--json] [--source id=path]...` | no | Print a file's content; with `--json`, `{ ref, revision, encoding, content }`. Scripts read the revision they will pass to `put`. |
| `artidir put <file or ref> (--base <revision> \| --create) [--from <path>] [--by <name>] [--run <id>] [--propose --as <name>] [--json] [--source id=path]...` | yes | Write standard input (or `--from`) to a file inside an app's `data/`, exactly as a guest save does: a digest-guarded replace (`--base`) or a no-clobber create (`--create`), the JSON and schema checks, the parent-directory lock, and history. `--by` names the writer, such as the agent, for history to keep as declared; it grants nothing ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)). Without `--by`, a nonempty `ARTIDIR_BY` in the environment names the writer, so an agent that a runner starts with it set names itself. `--run` names the run the write belongs to, so the user lists and undoes a run's writes together; without it, a nonempty `ARTIDIR_RUN` does. Its id is lowercase letters, digits, and hyphens, at most 64, beginning with a letter or a digit; any other is dropped and the write goes on; it grants nothing. `--propose --as <name>`, given together, keep the content as the proposal of the agent `<name>`, which the Agents settings must hold a set for, and change no file: judged as the write would be, with every refusal it would meet, and kept for the user to accept or reject ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)). It proposes anything `put` may write, attributed to that name and counted against its bounds, even where the name's set proposes nowhere: the command line names the file, and the set is not read for it. It prints the proposal's id, `p-` and 16 hex digits, in place of a revision: the work waits for the user. `get` reads the disk, so a later proposal for the file is guarded by the disk and based there. A name out of the grammar of `artidir mcp --as` is a usage error; `--by` names no one in a proposal, which is the agent's. For scripts, scheduled jobs, and coding agents. |
| `artidir delete <file or ref> --base <revision> [--by <name>] [--run <id>] [--json] [--source id=path]...` | yes | Delete a file inside an app's `data/`, exactly as a guest's remove does: a digest-guarded delete of the revision `--base` names, so a file another writer changed since is `conflict` and stays, and history keeps the bytes, which a restore or an undo of the run brings back. It deletes only the file it names, never the app's entry, a receipts file that the outbox of an app whose `data/` holds it names, which `take` and `settle` keep, or anything outside `data/` ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)). `--by` and `--run`, or `ARTIDIR_BY` and `ARTIDIR_RUN` without them, name the writer and the run as they do for `put`. An agent that fills an app removes each file it takes from the app's inbox this way ([`format.md` §3.8](format.md#38-what-an-app-takes)). |
| `artidir take <app> [--kind <kind>]... [--max-age <duration>] [--by <name>] [--json] [--source id=path]...` | yes: the app's receipts | Take the oldest file of the app's outbox that has no receipt ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)), of the kinds `--kind` names: write `pending` for it in the receipts, then print its content; with `--json`, `{ reportVersion, id, ref, revision, content }`, the outbox file's Ref and revision. On the way it settles `refused` a file that is not its shape, and `expired` one older than `--max-age` or an answer to what no longer waits as it was shown. With nothing to take it exits 1 with `not_found`, so a loop ends there. For a program the user runs that carries an outbox out: it runs nothing, and what it prints is data (§2.4, [decision 48](../docs/decisions.md#48-taking-an-outbox)). |
| `artidir settle <app> <id> <status> [--note <text>] [--by <name>] [--json] [--source id=path]...` | yes: the app's receipts | Set what became of the outbox file `id`, whose receipt `take` left `pending`: `done`, `failed`, `refused`, `expired`, or `unknown`, with `--note`, at most 500 characters, as its note. Any other receipt, or none, is refused with `conflict`. Prints the receipts' new revision; with `--json`, `{ reportVersion, id, status, ref, revision }`, the receipts' Ref and revision (§2.4). |
| `artidir logs <appdir> [--limit N] [--since <time>] [--json] [--source id=path]...` | no | Print what the app's guest last reported — errors, rejected promises, CSP violations — from the machine-local diagnostics log ([`refs-and-storage.md` §9](refs-and-storage.md#9-diagnostics)). `--since` takes an RFC 3339 time, or a duration back from now written as a card's `expect` is ([`format.md` §3.1](format.md#31-agent-cards)), such as `PT2M` or `P1D`. For coding agents that cannot see the window. |
| `artidir open <file or ref> [--source id=path]...` | no | Ask the desktop app to open an artifact through the URL scheme of §5, then return; nothing waits for the window. A coding agent opens the app it changed, then reads `artidir logs --since`. |
| `artidir doctor [--json]` | no | Report stale `.artidir-tmp-*` files, watcher limits, and source availability, for the sources machine state names (§2.1). It writes nothing, not even a machine-state or workspace folder that does not exist yet, and starts no core, so it answers where a core would not start, as where machine state's folder cannot be opened. |
| `artidir usage [--json]` | no | Report how artidir was used on this machine, from what machine state already keeps (§2.3): the days each app was shown, week by week, and who wrote where. It reads machine state alone — no source is opened — writes nothing, and sends nothing. |
| `artidir serve` | via the core only | Run the device listener as a host of its own, in the foreground, until it is stopped: for a machine with no desktop app, which the user keeps running with their own service manager ([decision 54](../docs/decisions.md#54-cores-elsewhere)). It starts `artidir core --listen` as the desktop app starts it — the same first line, limits, principal, and grants — on `127.0.0.1` at the port `devices.json` holds, only while it says the listener is on, over the workspace machine state names (§4), and holds its standard input, so the listener ends with it however it ends. It reads the record again each second, and a change to whether the listener is on, to its port, or to a device's record ends the listener and every connection with it, and starts it again as the record now says: at the new port, or not at all. A change to `reach` alone ends nothing. A record that is absent, cannot be read, or breaks a rule reads as off, as it does everywhere, and serves nothing; so does one that names no port. A port another program holds — the desktop app's listener, on a Mac — on loopback or on every address, which it learns by connecting to the port, binding nothing while it waits, is waited for and never taken. Its listener's bind is its only one: it starts a listener only once the port has refused connections at four looks in a row, a second apart, so a listener the desktop app is restarting binds it first; after a listener of its own ends, because another program won the bind or on its own, the same looks tell which: a port that answers at one of them is waited for, and only one that refuses them all ends `serve`. A look that is neither taken nor refused within a second counts as held. A port bound but not listened on refuses a connection, so it is not seen: the listener binds beside it where the system allows that, and otherwise fails its bind and says so, and `serve` ends with exit 3. Each of these it says once on standard error, with the listener's own line, the address it listens on; nothing it writes names a device or a secret. A signal ends it as the system ends any process, and the listener with it; a request the listener had not finished is not saved, as when the desktop app quits. Machine state it cannot open is exit 3, as for every command, and so is a listener that ends on its own, whatever kept it from its port, or a look at the port that fails for another reason than a refusal or the wait, for the service manager to start it again. It installs nothing. |
| `artidir device list [--json]` | via the core only | List the devices that may reach this machine's core, with what each may write, and whether the listener is on, at which port, and how devices reach it: `devices.get`. With `--json`, `{ reportVersion, devices, revision }`, `devices` as `devices.get` gives it, with no digest. Each `device` subcommand is for a machine with no window ([decision 54](../docs/decisions.md#54-cores-elsewhere)); where a window is the machine's shell, Settings › Devices does the same. Each does what the shell's `devices.*` call does, and nothing else: it starts a core helper of its own, `artidir core --stdio`, over machine state's sources, and owns its standard input, so it is the shell by the rule of [`api.md` §1](api.md#1-transport-neutral-envelope); it calls nothing but `devices.get`, `devices.add`, `devices.renew`, and `devices.set`, and each `devices.set` over the revision it read, so a change made meanwhile is `conflict`, exit 1, and nothing is retried but `add`'s removal of a device whose apps were refused. A device is named by its id, or by a name only one device has: a name two devices share is a usage error, and one no device has `not_found`. Machine state it cannot open is exit 3, as for every command. The helper, as at every start, tops a chosen workspace's seeds up ([`refs-and-storage.md` §7](refs-and-storage.md#7-seeding)). A listener `artidir serve` runs ends every connection at each change; the desktop app's listener is restarted by the app after its own changes, so on a Mac where it runs, a connection of a device this command removed or changed runs nothing more and hears no notification, a request it has running stops at its first step once the listener has seen the change, and is answered, and the connection, whose change the listener sees within 100 milliseconds and one look of the record, ends once what began is answered, within `GuestRequestMaxSecs` of then, and is cut past that ([`api.md` §1](api.md#1-transport-neutral-envelope)). |
| `artidir device add <name> [--everything] [--app <ref>]... [--json]` | yes: `devices.json` | Add a device named `<name>`, `devices.add`, holding everything a device may be given with `--everything` ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)), or give it the apps in `main` whose `data/` it may write, `devices.set`. Print its id, its secret, and the link that pairs (§5.1) when the record says how devices reach this machine, else the secret alone and how to say that. The secret is printed this once, on standard output, and kept nowhere; nothing else a `device` subcommand prints names one. When the apps are refused, the device is removed again, over the record read again so a change made meanwhile stays, its secret is never printed, and the refusal is exit 1; should the record change under each of three tries, the command says the device's id and that `device remove` removes it. With `--json`, `{ reportVersion, id, name, secret, link? }`. |
| `artidir device set <device> [--name <name>] [--everything] [--no-everything] [--app <ref>]... [--no-apps] [--documents] [--no-documents] [--json]` | yes: `devices.json` | Rename a device, give it everything or only what it is given by name, give it the apps `--app` names in place of those it had, or none, and let it write documents or not ([`capabilities.md` §3](capabilities.md#3-principals-and-minting)): `devices.set`. What it is not told stays as it was, the mounted folders a window gave it among it. Prints the record as `device list` does. |
| `artidir device renew <device> [--json]` | yes: `devices.json` | Give a device a new secret, `devices.renew`: the old one reaches nothing from then on. Prints the new one as `device add` does. |
| `artidir device remove <device> [--json]` | yes: `devices.json` | Remove a device, `devices.set`. Prints the record as `device list` does. |
| `artidir device on [--port <port>] [--reach <host>] [--reach-port <port>] [--no-reach] [--json]` | yes: `devices.json` | Turn the listener on, at `--port`, 1024 to 65535, or the port the record holds; with neither it is a usage error, since a listener with no port serves nothing. `--reach` says the name or address devices use for this machine, and `--reach-port` the port their carrier forwards, when it is not the listener's own: what only the pairing link carries ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)); `--no-reach` forgets both. `devices.set`. Prints the record as `device list` does. |
| `artidir device off [--json]` | yes: `devices.json` | Turn the listener off, `devices.set`; each device stays. Prints the record as `device list` does. |
| `artidir core --stdio` | via the core only | Run the core helper for the desktop app ([`api.md` §1](api.md#1-transport-neutral-envelope)). Internal: started by the desktop app, and by `artidir device`, each of which owns its standard input; not a stable interface for other callers. |
| `artidir core --listen <address>` | via the core only | Run the device listener on `<address>`, an IP literal on loopback and a port, such as `127.0.0.1:7790`; another address is a usage error. It serves the devices `devices.json` names while it says the listener is on, each over its own connection ([`api.md` §1](api.md#1-transport-neutral-envelope), [decision 40](../docs/decisions.md#40-devices)), and writes one line to standard error, the address it listens on. It ends when its standard input closes. Internal: started by the desktop app, or by `artidir serve`, which holds that input. |

The table is the command's surface: every verb and flag the `artidir`
binary defines is in it, and every one it names is defined. A test in
`hosts/cli` holds the two together; the only flags it leaves out are
hidden test seams it names with their reasons.

## 2. Reports

`--json` output is one JSON object with `"reportVersion": 1`. Reports are
**path-free**: they carry rels relative to each argument directory and never
absolute paths, user names, or host names. The `check` report schema is
[`schemas/report.v1.schema.json`](schemas/report.v1.schema.json).

Text output — a report printed without `--json` — shows each name (a
folder, a file, a source, a device) and each piece of text a guest wrote (a log
entry's source and message) on its own line, with nothing in it that a
terminal acts on or that hides from the reader. One rule judges each
character of such text, and the characters that move or hide text are
those it writes out, as `\n`, `\r`, `\t`, or `\u{…}` in lowercase hex:
control characters (Unicode Cc, the escape and the line breaks among
them); U+2028 and U+2029; every default-ignorable code point (Unicode's
`Default_Ignorable_Code_Point`, `DerivedCoreProperties.txt`) — the
bidirectional marks, embeddings, overrides, and isolates (U+061C,
U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069), the invisible
U+00AD, U+034F, U+115F, U+1160, U+17B4, U+17B5, U+180E, U+200B, U+2060
to U+2065, U+206A to U+206F, U+3164, U+FEFF, U+FFA0, U+1BCA0 to U+1BCA3,
and U+1D173 to U+1D17A, the joiners U+200C and U+200D, the variation
selectors (U+FE00 to U+FE0F, U+E0100 to U+E01EF, and the Mongolian
U+180B to U+180D and U+180F), the tags (U+E0000 to U+E007F), and the
code points reserved in U+FFF0 to U+FFF8 and U+E0080 to U+E0FFF; and the
interlinear annotation characters U+FFF9 to U+FFFB, which hide the text
they annotate. Of these it keeps only what means something where it
stands:

- U+FE0E or U+FE0F right after a character with emoji variation
  sequences (`emoji-variation-sequences.txt`); after `#`, `*`, or a
  digit, the bases of the keycaps (`emoji-test.txt`), only U+FE0F, and
  only when U+20E3 follows, as in a keycap;
- U+200C or U+200D right after a virama (canonical combining class 9)
  and right before a letter (general category L) it keeps;
- U+200D right after a consonant and its virama that it makes a letter
  of, one Unicode later encoded as one character: Malayalam U+0D23,
  U+0D28, U+0D30, U+0D32, or U+0D33 with U+0D4D, the chillus U+0D7A to
  U+0D7E, and Bengali U+09A4 U+09CD, khanda ta U+09CE;
- U+200C between a character of Joining_Type L or D and one of
  Joining_Type R or D, with only characters of Joining_Type T between,
  as RFC 5892's CONTEXTJ has it;
- U+200D between two Extended_Pictographic characters, the first
  followed by its U+FE0F or by a skin tone (Emoji_Modifier, U+1F3FB to
  U+1F3FF);
- the tags after U+1F3F4 of the three flags Unicode recommends: England,
  Scotland, and Wales (the tags of `gbeng`, `gbsct`, or `gbwls`, then
  U+E007F; the tag sequences fully qualified in `emoji-test.txt`).

Each is judged by the characters around it that the rule keeps: one it
writes out is no base of anything and breaks every sequence it stands
in, so a selector after U+2028, after U+FFF9, or after another selector
is written out. The tables come from the Unicode 18.0 data files, kept
with their generator in the repository and never fetched when anything
is built ([`xtask/unicode/`](../xtask/unicode/README.md)), and the
windows run the same ones
([`clients/swift/TextTables.swift`](../clients/swift/TextTables.swift)),
tested against the same cases as the core
([`clients/swift/TextVectors.txt`](../clients/swift/TextVectors.txt), a
copy of the core's
[`base/src/text/vectors.txt`](../base/src/text/vectors.txt)).
It is the one rule for text a person reads: history removes what it
writes out from a writer's declared name ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)),
and the MCP host from an app's name in its tool's description
([`mcp.md` §4](mcp.md#4-mcp-apps-resources)); text cut after it is
cleaned is cleaned again, so a cut leaves no joiner without what it
joins. A device's name is refused by a narrower set, when it is given
and when `devices.json` is read
([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)),
so that a name the user gave with a variation selector or a filler costs
no device its access, and it is shown by this rule, as every other name
is. Everything else, Arabic and emoji included, is written as it is, and
so is a backslash: `--json` is the exact form.

```jsonc
{
  "reportVersion": 1,
  "tool": { "name": "artidir", "version": "0.1.0" },
  "results": [
    {
      "root": "apps/tasks",               // as given, normalized to a rel when possible
      "artifacts": [
        {
          "rel": ".",
          "kind": "app",
          "manifest": { "arti": 2, "state": "valid" },
          "contract": { "entry": "app.html",
                        "data": { "writable": true, "files": 3 },
                        "schemas": [{ "match": "board.json", "schema": "schemas/board.v1.json", "state": "valid" }],
                        "network": { "hosts": [] } },
          "issues": [{ "code": "field_inert", "severity": "advisory", "at": "/views" }]
        }
      ]
    }
  ],
  "summary": { "errors": 0, "warnings": 0, "advisories": 1 }
}
```

Severities: `error` (ignores the manifest or blocks a write), `warning` (degrades),
`advisory` (informational). An issue that names a URL, `external_code`,
carries it in `url` ([`format.md` §7](format.md#7-validation)), as the
entry gave it; text output writes it after the code, shown as a name is.

A result lists its argument itself (`rel` `.`) and every folder below it that
is an app or has a manifest, in rel order, never through a symbolic link;
a contract's paths are relative to its app folder.

Report shapes are pinned by golden files under `hosts/cli/testdata/golden/`.
A change that alters a golden requires a spec change here in the same commit.

### 2.1 The doctor report

`artidir doctor` looks at the machine as every artidir process on it sees it:
machine state, the sources it names (§4), the watcher, and the artidir
skill where agents read skills (§4). Its schema is
[`schemas/doctor.v1.schema.json`](schemas/doctor.v1.schema.json).

```jsonc
{
  "reportVersion": 1,
  "tool": { "name": "artidir", "version": "0.1.0" },
  "state": { "present": true, "temporary": [], "truncated": false },
  "workspaceChosen": true,
  "sources": [
    { "id": "main", "kind": "main", "available": true,
      "temporary": [{ "folder": "apps/tasks/data", "name": ".artidir-tmp-5f0c2a9e1b7d3c48",
                      "kind": "file", "bytes": 412, "modified": "2026-09-28T21:14:03Z" }],
      "truncated": false },
    { "id": "books", "kind": "mounted", "available": false }
  ],
  "watch": { "backend": "fsevents", "recursive": true, "maxPaths": 1024 },
  "skills": [
    { "place": "agents", "state": "current" },
    { "place": "claude", "state": "stale" }
  ],
  "issues": [
    { "code": "temporary_left", "severity": "advisory", "at": "/sources/0/temporary" },
    { "code": "source_unavailable", "severity": "warning", "at": "/sources/1" },
    { "code": "skill_stale", "severity": "warning", "at": "/skills/1" }
  ],
  "summary": { "errors": 0, "warnings": 2, "advisories": 1 }
}
```

- **Sources**: `main`, then each mounted source, in the order and with the
  folders machine state gives them — the workspace folder `sources.json`
  names, or the default one — each with whether it is available, judged as
  every artidir process's table judges it
  ([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)): its folder
  opens, and is not, does not lie inside, and does not hold machine state
  or an earlier source's folder. One that overlaps an earlier source names
  it in `overlaps`. `workspaceChosen` says whether `sources.json` names a
  workspace folder. A source is named by its id only.
- **Temporary files**: every `.artidir-tmp-*` file or folder in an available
  source and in machine state, which a write leaves behind when it stops
  before its rename ([`refs-and-storage.md` §5.3](refs-and-storage.md#53-never)).
  Each is named by the folder that holds it — a rel of its source or of
  machine state, `.` for the top — and its own name, with its kind, its
  bytes (for a staged folder, those of the files in it), and when it last
  changed. A write in progress holds one only for a moment; one that stays
  is stale, and its user may remove it once no artidir is writing. The search
  follows no symbolic link, enters no hidden folder but the `.artidir/` at
  the top of a source — the workspace's settings, which a folder that was
  once the workspace keeps — and no staged folder, and stops at
  `ScanMaxDepth` and at
  `ScanMaxEntries` entries in each source and in machine state, with
  `truncated`.
- **Entry links**: in each available source, the folders the same search
  reaches whose entry — `app.html`, or the one a valid manifest names —
  is a link the core does not follow, or lies in a folder that is one: a
  link that leaves the source, loops, or reaches nothing. Every reader
  takes such a folder for no app, so it shows as a plain folder; but the
  walk at a write cannot tell what it names, so it refuses, in that
  folder and below it, every write a create-only folder or a device's
  documents grant would make (`entry_unknown`,
  [`capabilities.md` §1](capabilities.md#1-model)). Each is named by its
  rel, `.` for the top, in rel order, at most `EntryLinksMax` in
  `entryLinks`, and `entryLinksMore` counts the rest; neither is there
  when there is none. Where it is a source's top, a device writes no
  documents in that source: no documents grant is minted for it where
  the link leaves the source or loops, and the one minted where it
  reaches nothing refuses every write. The fix is the user's: remove the
  link, or replace it with a file. A folder whose manifest is ignored,
  which the walk cannot read either, is not named here: `check` names
  what is wrong with its manifest (§2).
- **Watching**: `backend` is `fsevents`, one recursive stream per source
  (`recursive: true`), or `inotify`, a watch per folder; `maxPaths` is
  `WatchMaxPaths`. With inotify, `system` gives the kernel's limits per
  user: `maxUserWatches` and `maxUserInstances`.
- **Agent skill**: artidir's skill in each place agents read skills
  from, by the place's name — `agents` (`~/.agents/skills`, the
  Agent Skills convention) and `claude` (`~/.claude/skills`, Claude Code) —
  in that order, below the home folder; none without one. Each is
  `absent` (nothing named `artidir` there, or a link that leads to no
  folder, as when the app it names was moved), `unmanaged` (a file, or a
  folder whose `artidir-skill.json` is not a file of its own: the skill is
  not artidir's), `current` (the marker records the skill this artidir
  carries), or `stale` (it records another, or cannot be read). A link of
  that name is judged by the folder it leads to; no link inside that
  folder is followed. `doctor` only says so: nothing replaces what is
  there but Install Agent Skill… and Set Up… (§4), on the user's click.
- `at` is a JSON Pointer into the report.
- `hint`, on the issue that says a start would stop, `state_unopened`, is
  the hint that start's refusal gives (§2.2), from the same source: a
  fixed English sentence naming the next step. No other issue carries one.

| Code | Severity | When |
|---|---|---|
| `state_absent` | advisory | Machine state does not exist yet: no artidir has recorded anything on this machine, and the only source is the default workspace |
| `state_unopened` | error | Something is at machine state's path, or its path cannot be looked at, and it does not open as a folder that can be searched: a file in its place, or a folder whose permissions refuse reading or searching it. Every command that starts a core stops, exit 3, and says "the machine-state folder cannot be opened", with the hint that says where machine state is (§2.2), the one the issue carries; the text report gives the same words below machine state. `doctor` judges the folder as a start does, `state.present` is true, and nothing in the folder is looked at, so no issue of its files or its temporary files is said |
| `sources_invalid` | warning | `sources.json` cannot be read or does not parse: every artidir process uses the default workspace and no mounted folder until it is fixed |
| `source_unavailable` | warning | A source's folder cannot be opened: what is in it is out of reach until it is back |
| `source_overlaps` | warning | A source's folder is, is inside, or is around an earlier source's: it is not available, so that no file has two Refs, until one of them is unmounted or moved |
| `source_machine_state` | warning | A source's folder is, is inside, or is around artidir's machine state: it is not available until it is unmounted or moved |
| `temporary_left` | advisory | A source or machine state holds temporary files |
| `scan_truncated` | advisory | The search of a source or of machine state stopped at its bound |
| `entry_link` | warning | A source holds folders whose entry is a link that leaves the source, loops, or reaches nothing: each shows as a plain folder, yet takes no file a create-only folder or a device's documents grant would write in it or below it, until the link is removed or replaced with a file |
| `watch_limit_low` | warning | With inotify, the kernel allows fewer watches per user than `WatchMaxPaths`, or fewer instances than there are available sources |
| `skill_stale` | warning | The skill of artidir's that agents read there is from another version: its instructions may not match this artidir until the user installs it again |
| `skill_unmanaged` | advisory | Something named `artidir` where agents read skills is not artidir's skill, and artidir never replaces it |

`doctor` exits 0 whatever it finds, and 3 when it cannot tell where machine
state is (with `--json`, an `internal` refusal, §2.2).

### 2.2 Refusals

With `--json`, every outcome of a verb but a usage error is one JSON object
on standard output, and nothing is written to standard error. When the verb
refuses or cannot run, that object is the refusal:

```jsonc
{
  "reportVersion": 1,
  "error": {
    "reason": "exists",                       // spec/api.md §5
    "ref": "main:apps/tasks/data/board.json", // the fields that reason carries
    "hint": "The file exists. Read its revision with artidir get --json, then replace it with --base."
  }
}
```

- `reason` is one of the core's ([`api.md` §5](api.md#5-errors)), with the
  fields that reason carries there — a conflict's `current` among them.
  Before a call reaches the core, an argument outside every known source
  is `unavailable` and one that is not a Ref of a known source is
  `invalid_ref`, with no field of their own; a verb that cannot run here, as
  when there is no machine state, is `internal` (exit 3).
- `hint`, where one helps, is a fixed English sentence naming the next
  step: after `conflict`, `exists`, a `forbidden` whose `detail` is
  `read_only`, `link`, or `entry_unknown` — or `not_granted`, for `put` and `delete` —
  a `too_large` whose
  `cap` is `DataMaxFiles`, an `unavailable` whose `detail` is
  `storage_full` or `denied`, an argument outside every known source,
  `invalid_ref`, and missing machine state or machine state that cannot
  be opened, whose hint says where machine state is. The hints after the core's
  refusals are one table with the MCP host's
  ([`mcp.md` §3](mcp.md#3-tools)), which says each step in the words of
  its tools. `take` and `settle` decide some refusals themselves (§2.4),
  each with a hint of its own but `not_found`: an app without an outbox,
  `unsupported`; a full outbox, `too_large`; receipts that are not their
  shape, `invalid_json` or `schema_violation`; receipts other writers kept
  replacing, `busy`; something that is not a file where the receipts are
  named, `exists`; and `settle`'s `conflict` for a receipt that is not
  `pending`, which no `put` again mends. `put --propose` decides one: a
  name the Agents settings hold no set for is `forbidden` with `detail`
  `not_granted`, and a hint of its own that names the settings.
- The object is path-free like every report: it carries reasons and Refs,
  never the argument as typed, which may be a native path.

A usage error (exit 2) is a line on standard error, with `--json` or
without: an argument `clap` rejects, a `--source` that is not `id=path`,
names an id outside the source grammar, or repeats one, sources whose
folders overlap, or overlap machine state, or whose place against those
cannot be told, or a default workspace folder that overlaps machine
state where `sources.json` names none or names that folder by the same
path
([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)), a file `--from`
names that cannot be read, a `--since` that
is neither a time nor a duration, a section the contract does not have
(the line names those it has), a folder `check` cannot open, a template
`scaffold` does not have, a `dest` or a page it or `adopt` cannot use, a
device name that two devices share, `device on` with no port given or
recorded, and each one §1 and §2.4 call a usage error. Without
`--json`, a refusal is one line on standard error too, `artidir <verb>: `
and the reason, which may name the argument, and, where `--json` would
give a `hint`, that sentence on a line of its own after it, `hint: ` and
the sentence, so a reader that shows the reason's line keeps it.
`artidir core`, the core helper and the device listener, writes the
reason's line alone: the desktop app keeps the last line before the exit
as why it cannot start. The reason's line, a usage error's among them,
is shown as text output shows a name (§2): what moves or hides text in
the argument or in a Ref it names is written as an escape.

### 2.3 The usage report

`artidir usage` says how artidir was used on this machine, from two records
machine state already keeps: the days of use the desktop app writes in
`state.json` ([`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state))
and the changes in history's activity log
([`refs-and-storage.md` §8](refs-and-storage.md#8-history)). It reads those
and `sources.json`, opens no source, writes nothing, and sends nothing
([decision 37](../docs/decisions.md#37-use-report)).
Its schema is [`schemas/usage.v1.schema.json`](schemas/usage.v1.schema.json).

```jsonc
{
  "reportVersion": 1,
  "tool": { "name": "artidir", "version": "0.1.0" },
  "from": "2026-10-14T03:12:00Z",          // the oldest change counted
  "to": "2026-11-13T02:00:00Z",            // when the report was made
  "writes": { "shell": 3, "guest": 2, "cli": 4, "mcp": 0, "device": 0 },
  "weeks": [
    { "from": "2026-11-09",                // the week's Monday
      "used": [{ "ref": "main:apps/track", "count": 4 }, { "ref": "books:.", "count": 1 }],
      "daily": ["main:apps/track"] }
  ],
  "places": [
    { "ref": "main:apps/lab",
      "days": ["2026-11-05"],
      "writes": 4, "last": "2026-11-12T01:00:00Z",
      "writers": [
        { "principal": "cli", "by": "lab-agent", "writes": 3, "last": "2026-11-12T01:00:00Z" },
        { "principal": "cli", "writes": 1, "last": "2026-11-01T08:00:00Z" }
      ] }
  ]
}
```

- **A place** is an app, by its folder's Ref, or the top of a source,
  `<id>:.`, for what is in it outside every app. `places` lists every place
  with a day of use or a change counted, by Ref.
- **Days** are the days of use `state.json` holds for the place, newest
  first: calendar days as the user's Mac had them. Only the desktop app
  records them, so an app shown inside an MCP client has none.
- **Changes counted** are the creates, writes, deletes, and restores the
  activity log keeps under each source's current root; a `seen` record is
  no change. History's bounds are the report's: it reaches back
  `HistoryMaxAgeDays` at most ([`limits.md`](limits.md)). `writes` at the
  top counts them by principal kind; a place's `writers` by principal kind
  and by the key of history's `by` — the name a `cli` or `mcp` writer
  declared, or the name the user gave a device
  ([`refs-and-storage.md` §8](refs-and-storage.md#8-history)), shown as
  its newest change kept it — the one who wrote most first, each with its
  newest change.
- **A change counts in** the app whose `data/` it was made in: the folder
  above the first `data` in its Ref's path, where a guest and `artidir put`
  alone write. Another change counts in the nearest folder above it that
  is such an app or was shown as one, and otherwise at the top of its
  source. The report reads no source to tell, so a folder named `data`
  below the top of a source counts as an app's.
- **Weeks** start on Monday: the week of the report and the four before
  it, newest first, the span `DaysMax` days of use reach. The newest is the
  week of `to` in UTC, or of the newest day recorded when the user's
  calendar is a day ahead of it. Each lists the places used in it with on
  how many of its days, most first, and `daily`: the apps used on four or
  more of them. `weeks` is empty while no day of use is recorded.

`usage` exits 0 whatever it finds, an empty report without machine state
included, and 3 when it cannot tell where machine state is or cannot read
its history (with `--json`, an `internal` refusal, §2.2).

### 2.4 Taking and settling an outbox

`take` and `settle` keep an app's receipts as the format rules them
([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)),
for a program the user runs that carries the app's outbox out
([decision 48](../docs/decisions.md#48-taking-an-outbox)).
Each reads the app's manifest as `artifact.inspect` gives it: an argument
that is not an app, or an app whose manifest is not valid or names no
`outbox` with `receipts`, is `unsupported`. Each is a `get` and a `put` in
one: it mints `read` and `list` of the app named and `write` or `create` of
its receipts file
([`capabilities.md` §3](capabilities.md#3-principals-and-minting)), deletes
nothing, and starts nothing.

- **One replace decides.** Everything a verb changes is one replace of the
  receipts under the revision it read, or their create when they are
  absent. When another writer was first, `conflict` or `exists`, it reads
  again and decides again: 16 reads in all, then it refuses with `busy`,
  having written nothing, and may run again. So of two that take at once,
  one gets a file and the other the next. A create refused with `exists`
  whose next read finds no file means that something that is not a file,
  such as a link to nothing, stands where the receipts are named: `exists`,
  with the receipts' `ref`.
- **What is taken.** The outbox's files are the files directly in its
  folder as `catalog.list` lists them, so a link that stays in the app
  counts as the file it reaches, whose names are an id and `.json` in any
  spelling a filesystem may treat as the same, as a write of one reads its
  name ([`refs-and-storage.md` §5](refs-and-storage.md#5-writes)); a file
  whose name is no id is left as it is, since no receipt could name it. Of those with
  no receipt, `take` settles `refused`, with why in its `note`, each that
  is not its shape — not JSON, too large to read, failing the outbox shape,
  with an `id` that is not its name, an answer whose `id` is not the one
  its `item` and `digest` give, a file named as an answer that is not one,
  or with an `at` that names no time — whatever its kind. So a carrier
  takes an answer only from a file whose `id` is the one its `item` and
  `digest` give
  ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)),
  though it came past every door, as a program that writes the disk
  itself does. Then, of the kinds `--kind` names, or of every kind,
  it goes through the rest by `at`, as instants, and then by name: one
  older than `--max-age` is `expired`, and so is an answer whose `item` is
  not in the waiting file with the `digest` it holds, or whose waiting file
  is absent, not JSON, or not its shape. A waiting file that cannot be read
  now — refused, not downloaded, or not a file — says nothing of an answer:
  it gets no receipt and waits for a later take, as an outbox file that
  cannot be read now does. The first other one is taken, `pending`: it is
  read again, and given only as it was judged; changed or gone, the take
  decides again.
- **Every `pending` stays.** A run may hold more than one, and `take`
  cannot tell a run that stopped from one that is going; its worker ends
  it, `unknown`, at its next start. No `pending` receipt is dropped.
- **Nothing keeps two programs off one outbox.** Each, as it starts,
  settles `unknown` every `pending` it finds, so a second one, even for
  other kinds, ends runs still going, whose own `settle` is then refused
  with `conflict`.
- **The receipts stay bounded.** A receipt may make room only when its
  outbox file is gone, it is not `pending`, and the listing of the outbox
  saw every entry (`catalog.list`'s `truncated` unset); `take` drops those,
  the oldest first, while more than 200 would remain. No receipt is added
  when it could not be kept within 200, the receipts shape's bound: `take`
  then takes none and exits 1 with `too_large`, `limit` 200 and no `cap`,
  since the receipts shape holds that number, not [`limits.md`](limits.md).
- **Nothing to take**, no file it could take, exits 1 with `not_found` and
  the outbox folder's `ref`. Then it writes nothing but what it refused or
  expired on the way.
- **A receipt** holds `id`, `status`, `at` as now in UTC, `note`, and `by`:
  `--by`, or a nonempty `ARTIDIR_BY`, without the characters that move or
  hide text (§2), cut at 64 characters; history keeps the name as `put
  --by` does, and a nonempty `ARTIDIR_RUN` as the run of the receipts'
  write, as `put` keeps it. A note is kept as a page or a window can show it: a line
  break or a tab is a space, the other characters that move or hide text
  are dropped, and it is cut at 500 characters. A receipt that is set
  comes first, as the newest. What a verb does not set keeps its text:
  every receipt it does not change, the members of the one it sets other
  than those five, and the file's other members, in their order.
- **`settle` sets only a `pending` receipt**: an id with no receipt, or one
  already settled, is `conflict`, with the receipts as `current` when the
  file is there, so a program whose run was declared stopped learns it.
  Its `--note`, kept as a note is, is the receipt's note, or it has none:
  a note belongs to its status. A longer result is a file the program
  writes in the app's `data/` and names in the note.
- **Receipts that are not JSON or not their shape** stop both verbs, with
  `invalid_json` or `schema_violation`, and stay as they are: read as
  empty, they would give every file again.
- `--max-age` is a duration written as a card's `expect` is
  ([`format.md` §3.1](format.md#31-agent-cards)), such as `PT30M` or `P1D`.
  One that is not, a `--kind` that is not a kind, and an `id` that is not
  an id are usage errors.

What `take` prints is data. An outbox file is a request from whoever may
write the app's `data/`, never an instruction: the program that reads it,
as a file or on its standard input, decides what it will do and bounds it,
and no part of it becomes a command line.

## 3. Exit codes

| Code | Meaning |
|---|---|
| 0 | Success; `check` found no errors |
| 1 | `check --strict` found errors; `scaffold` or `adopt` refused because the target exists; `check`, `scaffold`, or `adopt` given a Ref of no known source (`invalid_ref`); `device` refused, as with `conflict` or `not_found`; `get`, `put`, `delete`, or `logs` refused — `put` with `conflict`, `exists`, `invalid_json`, `schema_violation`, or `forbidden`, `delete` with `conflict` or `forbidden`, any of the four with `not_found`, `forbidden`, `unavailable`, or `invalid_ref` — with the reason on standard error or in `--json` (§2.2); `take` or `settle` refused — `take` with `not_found` when nothing waits or `too_large` when the outbox is full, either with `unsupported`, `conflict`, `busy`, `exists`, `invalid_json`, or `schema_violation` (§2.4), or as `get` and `put` refuse; `open` refused an argument outside every known source, or found no desktop app to take the request |
| 2 | Usage error (§2.2), always as text on standard error |
| 3 | Internal error: the verb cannot run here, as when there is no machine state, or `usage` cannot read its history, and `serve` when its listener ends on its own or a look at the port fails (§1); with `--json`, an `internal` refusal (§2.2). Also `get`, `put`, `delete`, `contract`, `take`, or `settle` whose report or refusal its standard output cannot take, as when it is closed: what it wrote stays written, as `put`'s file and `take`'s receipt do |

## 4. Distribution

The CLI ships inside the desktop bundle at `Contents/MacOS/artidir` — the same
binary runs as the core helper — and as a standalone binary. The desktop app
links it into the `PATH` only on explicit user action (Settings ›
General › Command-line tool, or Set Up… on Home, below): a symbolic link
named `artidir` in `/usr/local/bin`, which every login shell's `PATH`
includes, or in `~/.local/bin`. It shows the link before making it, never replaces a file it
did not make — only a link to the tool of another copy of the app — and asks
for no password: where the user cannot write, it shows the command to run in
Terminal and writes nothing. The same click links the companion the bundle
carries beside it, `artidir-run`
([decision 51](../docs/decisions.md#51-the-companion)), by the same rules
and in the same folder: it runs nothing until the user runs it.

A release for Linux is one archive for each of `x86_64` and `aarch64`, with
the standalone binary and the three programs that go beside it, which run on
any distribution. `install.sh`, which the user runs, puts them in
`~/.local/bin` once the archive matches its published digest, asks for no
password, starts nothing, and updates them when it is run again
([`docs/releases.md`](../docs/releases.md#a-release-for-linux)).

The bundle also carries the `artidir` skill, `.agents/skills/artidir` without
its hidden files, at `Contents/Resources/skills/artidir`, with a marker,
`artidir-skill.json`, that records the digest `cargo xtask gen` gives the
skill. The desktop app links it only on explicit user action (Settings ›
Agents › Install Agent Skill…, the notice below, or Set Up… on Home): a
symbolic link named `artidir`, to the skill in its own bundle, in each place agents read skills
from — `~/.agents/skills`, the Agent Skills convention's, and
`~/.claude/skills`, Claude Code's. So the skill agents read is the one that
came with the app and its tool, through every update, while the bundle keeps
its place
([decision 43](../docs/decisions.md#43-releases)).
A link is artidir's when its text names the skill in an app's bundle,
`…/<name>.app/Contents/Resources/skills/artidir`, whether or not that app
is still there; a folder is artidir's, a copy of the skill, when its marker
is a file of its own. For each place it shows what it will do before doing
it: make the link (and the folders above it), replace what is artidir's
there — a link to another app's skill, or a copy — or nothing, when the
link already leads to this bundle's skill, or something that is not
artidir's is there (another link, a file, or a folder without the marker),
which stays. A new link never goes over something that appeared meanwhile;
one that replaces takes its place in one step, and a copy it replaces is
moved to the Trash. It writes only where a place still holds what the
sheet showed, and asks for no password. Nothing installs or replaces the
skill by itself. `doctor` reports a stale one (§2.1), and the desktop app's
window says so too
([decision 43](../docs/decisions.md#43-releases)).
When the app starts, and again when a sheet that installs the skill closes, it
reads in each place the marker of what is artidir's there, up to
`SettingsMaxBytes` ([`limits.md`](limits.md)), and compares it with the
marker of the skill the bundle carries: the skill there is stale to the
window by `doctor`'s rule, when its marker records another skill or cannot
be read, and also when artidir's own link leads to no folder, which
`doctor` calls `absent`. This read takes no action of the user's, so it is
the least that tells: no link is followed but artidir's own, to the bundle
its text names, the marker is opened as itself, nothing else there is
read, and nothing is written. While the skill in a place is stale, each
main window names the place, as the sheet names it, and offers Install
Agent Skill… and Not Now. Not Now lasts until the app quits and is kept
nowhere.

The same read tells whether anything at all has the skill's name in those
places. While nothing has, Home offers to set agents up
([`docs/window.md`](../docs/window.md#home)). Set Up… shows every link of
the skill and of the command, each by the rules above, and Install makes
them: a place that changed since, or holds what is not artidir's, is left
as it is and named. The command goes where artidir may write, so nothing
asks for a password. No Thanks is kept in the app's preferences on that
Mac, and nowhere in the workspace.

All of these name a file inside the app, and so does the entry the app adds
to Claude Desktop ([`mcp.md`](mcp.md)). While the app runs from a place that
does not last — a volume mounted read-only, as a disk image is, or where
macOS runs a downloaded app until someone moves it — it shows none of them
and writes nothing: it asks the user to move it to the Applications folder
first, and offers to quit.

A release of the Mac app updates itself, once the user agrees
([decision 59](../docs/decisions.md#59-mac-app-updates)).
On its second launch it asks whether to check for updates, and sends no
request before an answer. Yes checks at most once a day while the app is
open; artidir › Check for Updates… checks once, whatever the answer was;
and Settings holds the choice, with the address asked. An update the daily
check finds opens no window by itself: it waits in the window, with or
without a core that runs, and in the app menu, which names it in place of
Check for Updates…. A check fetches one
file over HTTPS, the feed the bundle names, the same for everyone. The
request says `artidir` and one fixed language, the same for everyone, and
carries no version, cookie, parameter, or system profile. The feed is signed
with the project's key
and names the app it is for, and an archive is checked against the same key
before it is opened; one that fails installs nothing. An update installs on
the user's click, or at quit where the user turned that on, and quitting to
install runs the dirty-state guard as any quit does. Every other build of
the app carries no feed, so it asks nothing and offers no check. The core,
this command line, and the MCP host never look for a release.

`get`, `put`, `delete`, `take`, `settle`, `logs`, and `open` take a Ref
(`main:apps/notes/data/today.md`) or a path, which they resolve against the
sources in machine state (`main`
and mounted sources, or `--source id=path` where there is no desktop app), so
their Refs, locks, and history agree with the desktop. A Ref keeps a script
working wherever the workspace lives. A path names a file inside a source
whether or not the file or its folders are there yet, so `put --create` takes
one where it takes the Ref; one outside every known source is refused with
`unavailable`. An argument is read as a Ref when it has the shape of one
and names no existing path. Machine state is the platform's
folder unless `ARTIDIR_STATE_DIR` names another, and the default workspace is
`~/ArtidirSpace` unless `ARTIDIR_WORKSPACE` does, so scripts and tests can
run against their own, in folders apart. Either, or `HOME` where
machine state or the workspace is built from it (and where `doctor`
looks for skills), set and empty or only spaces names no folder: read as a path, it would name
the folder the command runs in, so a command that reads it refuses it in
words, exit 3, before it makes anything. `XDG_CONFIG_HOME`, which machine
state is built from off macOS, counts only when it names an absolute
path, as the XDG Base Directory specification says, and `~/.config`
stands in otherwise. `ARTIDIR_BY` stands in for the `--by` of `put`,
`delete`, `take`, and `settle`, and `ARTIDIR_RUN` for the `--run` of `put`
and `delete`; it also names the run of the receipts `take` and `settle`
write, which take no flag of their own for it. `put` prints the new revision (with `--json`,
`{ reportVersion, ref, revision }`, or the refusal of §2.2), or, with
`--propose`, the proposal's id (`{ reportVersion, ref, proposal }`); `delete` prints
`deleted <ref>` (with `--json`, `{ reportVersion, ref }`); and `logs --json` prints `{ reportVersion, app, entries }`,
newest first.

## 5. Opening in the desktop app

The desktop app registers the URL scheme `artidir`. It takes one form
([decision 24](../docs/decisions.md#24-agents-change-apps)), and makes one
more, for a device, which it never takes (below):

```text
artidir://open/<ref>
```

- `<ref>` is a Ref ([`refs-and-storage.md` §2](refs-and-storage.md#2-refs)),
  percent-encoded as a URL path; `:` and `/` may stay as they are.
  `artidir open` builds the URL from a Ref, or from a file path inside a known
  source (resolved as `get` and `put` resolve it), and hands it to the system
  opener. A native path never appears in the URL.
- The desktop app starts or comes forward and opens the artifact in a tab
  exactly as a click in its sidebar would: an app under its own contract, a
  file in its viewer; one a window of its own shows comes forward there
  instead ([`docs/window.md`](../docs/window.md#making-and-opening)).
  Opening grants nothing; an app that requests network hosts shows the
  consent sheet as it always does.
- An invalid Ref, an unknown or unavailable source, or a missing artifact
  opens nothing and says why. Any other URL form is refused.
- Spotlight, Shortcuts, Raycast, and links in the user's own notes can use
  the same URL.

### 5.1 The pairing link

Settings › Devices makes a link that pairs a device with this Mac
([decision 40](../docs/decisions.md#40-devices)),
and `artidir device add` and `renew` make the same link on a machine
with no window (§1):

```text
artidir://pair?name=<name>&host=<host>&port=<port>&secret=<secret>&key=<key>
```

- `name` is the name the user gave the device on the Mac; `host` the name
  or address the user said their devices use for this Mac (`devices.json`'s
  `reach`,
  [`refs-and-storage.md` §6](refs-and-storage.md#6-preferences-and-machine-state)),
  else this Mac's address on a Tailscale tailnet, read from its own
  network interfaces and asked of no network: of the interfaces that hold
  an address in Tailscale's prefix `fd7a:115c:a1e0::/48`, the first by
  name, and its IPv4 address in `100.64.0.0/10`, else that IPv6 address.
  Settings makes a link only when it has a host, since a link without
  one reaches no Mac by itself; a reader still takes a link without
  `host` and asks for it. `artidir device` takes the host from `reach`
  alone and reads no interface: a server's address on a tailnet is the
  user's to say, with `artidir device on --reach`;
  `port` the port the user's carrier forwards, else the listener's own, in
  decimal; `secret` the device's 64 lowercase hex digits; `key` the
  fingerprint of the key this Mac's listener proves itself with, 64
  lowercase hex digits too
  ([`api.md` §1](api.md#1-transport-neutral-envelope)). They come in
  this order, each once. A reader still takes a link without `key`, which
  verifies nothing, where its own rules let it.
- Each value is UTF-8 with every byte but `A–Z a–z 0–9 - . _ ~`
  percent-encoded, so `هاتف` on `fd7a:115c:a1e0::1`, port 443, is
  `artidir://pair?name=%D9%87%D8%A7%D8%AA%D9%81&host=fd7a%3A115c%3Aa1e0%3A%3A1&port=443&secret=<64 hex digits>&key=<64 hex digits>`.
  A reader decodes each value and takes no other name.
- The scheme is `artidir` whatever scheme a copy of the desktop app
  registers: the link is for the device's app.
- The Mac never takes it. Opened there, under either scheme, it opens
  nothing and says it belongs on the device, and its text — the secret —
  is never shown, said, or logged.
- Settings shows it once, after a device is added and while it has a
  host, with the secret: as a QR code with four light modules on every
  side, and to copy. Neither is kept. Without a host, Settings shows the
  secret alone and where to say one; the code shows as soon as there is
  one. The device's app asks the user
  before it pairs; a device that pairs from it keeps `key` with where the
  Mac is, and says hello with the secret as any device does, over TLS,
  only to a listener that proves it holds that key (`api.md` §1).
