# run

`artidir-run`: the companion that starts the agents the user enabled on
this machine, and runs only what they enabled. It ships beside the `artidir`
command, in the Mac app and in the release for Linux. Decision:
[51. The companion](../docs/decisions.md#51-the-companion).
This file owns its commands.

It is a program of its own. Of this workspace it links only
`artidir-base`, the code the core shares that grants nothing, and
`artidir-fs`, the secure roots it opens an agent's folder through
([decision 56](../docs/decisions.md#56-shared-crates)),
and no program of the workspace links it or starts it (`cargo xtask
check` holds both). It reads the workspace only through the `artidir` command's
reports, as an agent's script does, and none of the core's machine state.
It opens no socket, has no window, and sends no notification. The core,
the `artidir` binary, and the desktop app run nothing. In the workspace
`artidir-run` writes only in the folder of an agent on its list: the card's `runner` and
`expect`, a record of a start it refused, and `state/` and `runs/` when
they are missing.

## Commands

| Command | Does |
|---|---|
| `artidir-run enable <agent folder> [--every <duration>] [--gap <duration>] [--follow [--yes]]` | Puts the agent on the list, as its folder is now, keeps the copy of it that runs, and writes its card's `runner`. The folder is named by its path: a Ref names no place on disk this program can see. Enabling an agent that is on the list again takes its folder anew, and its copy. With `--follow`, each start runs the folder as it is then ([below](#following-a-folder)): without `--yes` it says what that means and changes nothing. |
| `artidir-run disable <agent>` | Takes the agent off the list, removes its copy, and writes its card's `runner` back to `by hand: sh run/run.sh`, with no `expect`, when it still names `artidir-run` and no link leads to its folder. |
| `artidir-run start <agent>` | Asks the service to start the agent at its next look, as it was enabled, or, with `--follow`, as its folder is then. Refused when no service runs. |
| `artidir-run status [--json]` | Each agent on the list: its rhythm, what it watches and does not, its last start, whether it follows its folder and what it last took of it, what holds a start that is due, and why it did not start when it did not. With `--json`, one report (below). |
| `artidir-run install [--yes]` | Shows the service whole — its file and the service manager's commands — and, with `--yes`, makes it the user's own service: one `launchd` agent on a Mac (`~/Library/LaunchAgents/com.artidir.run.plist`), one `systemd` user unit on Linux (`~/.config/systemd/user/artidir-run.service`). The service names the link that leads to this program in `~/.local/bin` or `/usr/local/bin`, where there is one, and never a path in an app's bundle: with no link to such a program, it is refused. |
| `artidir-run uninstall [--yes]` | Shows, and with `--yes` removes, the service. The list stays for a later install. |
| `artidir-run serve` | The service, in the foreground, for a system with no service manager it knows. One runs at a time. |
| `artidir-run version` | Its version. |

`<agent>` after `enable` is the folder's path; after `disable` and
`start`, its path (as typed first, then where its links lead), its Ref
as `status` shows it, or its folder's name when one agent on the list
has it. A duration is written as a card's `expect`
is ([`spec/format.md` §3.1](../spec/format.md#31-agent-cards)): `PT10M`,
`PT1H`, `P1D`, `P1W`. It exits 0 when it did what it says, 1 when it
refused, 2 for a usage error, and 3 when it could not do it (a list it
cannot read or write). Every command but `version`, which reads
nothing, refuses to run as root, `status` among them, before it reads
the list or an agent's folder: no list is root's own, and a walk of a
user's folders as root could be led by a link to open what the user
could not.

### What `enable` takes

An agent's folder holds a card, `arti.json` with an `agent`, that
`artidir check` finds valid and that reads here as the core reads it,
and a `run/run.sh`. Any other folder is refused, and so is an agent whose card says it runs in the cloud or in a
provider's product, and a folder whose name begins with a dot, which
artidir reads no card in. So is a folder that
holds a symbolic link, a file that is not a plain file, or a name that
holds a control character, anywhere but its `state/` and `runs/`, and
one whose top holds a name the copy gives
a link (below) as anything else: `state` or `runs` that is not a folder,
`arti.json` that is not a file, or one of them in another case, which a
folder that ignores case could not hold beside the link.

At `enable` it takes the folder's **digest**: the name, the bytes, and
the owner's executable bit of every file but those of `state/` and
`runs/`, `arti.json`, and a plain file named `.DS_Store` at any depth,
which Finder leaves in a folder it opens. A file made executable after
`enable` is a change, as its bytes are.
From the same bytes, read once, it writes the **copy** that runs, in its
own folder (below): each of those files, in a folder of the agent
folder's own name, owner-only, a file keeping its owner's executable
bit. In the copy, `state`, `runs`, and `arti.json` are links to the
agent folder's own, which stay in the workspace: a run keeps its state
and records there, and a worker reads the card, and finds the workspace
through it. It finds the
**outboxes** it watches: for each receipts file the card's `fills` name,
the outbox folder its app's manifest names beside it, placed on disk only
in the agent's own source, which `artidir get --json` confirms by naming
its Ref. Both are fixed until the agent is enabled again; `status` says
when the card's `fills` differ.

### What starts a run

- its rhythm, `--every`, counted from its last start, or from `enable`;
- a new name in an outbox it watches (a hidden name is a writer's file on
  its way in), no sooner than the gap after its last start: ten seconds,
  or the longer one `--gap` names; files already waiting when the service
  starts start one run;
- `artidir-run start`.

Before each start, in this order:

1. It opens the folder again, once, by the path it was enabled at, and asks
   the system where what it opened is. When a link now leads to it, at the
   folder or above it, it starts nothing and writes nothing there, and
   `status` says so. Everything else it reads or writes there before the
   start goes through the folder it opened, each name below opened from the
   one above with no link followed, so a link put in after that leads
   nothing.
2. It looks at the digest. When it differs, it starts nothing, `status` says
   what changed, and it writes one failed run record in the agent's `runs/`
   for each change, as `record.py` writes one, with the job `artidir-run`: a
   script the user fixed does not run as it was in silence.
3. It looks at the copy. When its digest differs, a link in it does not name
   what `enable` made it name, or there is none, it starts nothing, `status`
   says the copy is not as it was enabled, and one failed record says so for
   each change; enabling the agent again makes a new one.
4. It makes the agent's own `state/` and `runs/` when they are not there, as
   its run would; one that is a link or not a folder starts nothing.

Otherwise it runs `/bin/sh run/run.sh` of the copy, from the copy, in a
process group of its own, with `HOME`, `USER`, `LOGNAME`, `SHELL`, `TMPDIR`,
`ARTIDIR_STATE_DIR`, and `ARTIDIR_WORKSPACE` as it was given them, `PATH` set
to `/usr/bin:/bin:/usr/sbin:/sbin`, `ARTIDIR_RUN` set to a new run id, and
`ARTIDIR_RUN_FOLDER` set to the agent's own folder as it was checked: the
copy's `state`, `runs`, and `arti.json` are links, and a run learns where it
may write from this, which only the companion sets.

A start that is due waits while the run it last started for that agent is
still going, and while four runs are going. `run.sh`'s lock still turns away
a second run of an agent started some other way. Each start, due or refused,
consumes what made it due; the next comes at the next rhythm, change, or
`start`.

A run executes the copy, never the workspace's files, so a file of the
agent's folder changed while a run goes changes nothing that run
executes, and stops the next start until the agent is enabled again.
What it does not hold: another program running
as the user can write the companion's own folder, the copies among
them; a script can run what is in its own `state/`, which the digest
leaves out; a program outside the folder is as the machine has it; once
a run has started, a link put in the place of the agent's `state/` leads
what it writes there; and a process a run leaves going with its standard
input closed holds no copy, which may then be removed under it.

A copy that no entry names — the agent disabled, or enabled again — or
that a followed folder no longer runs is
removed by the next `enable` or `disable`, or at the service's next
look, unless a run still holds it. A run that is still going reads its
copy to its end, though the service that started it ends first: its
standard input is the copy's `.held`, empty, locked shared, and a copy
is removed only once nothing holds that lock. Only a name a copy could
have is touched, never through a link, and the agent's own `state/` and
`runs/` are never removed.

### Following a folder

An agent enabled with `--follow` runs its folder as it is. When the digest
differs at a start, the companion takes the folder anew, under every rule of
[What `enable` takes](#what-enable-takes), once two looks thirty seconds
apart give the same digest, so a folder half saved does not run; the start
waits, and what made it due is kept. It makes a new copy and starts it, and
`status` says when it took it and which files changed. It writes no run
record of that: one would stand as the agent's newest run and hide a
failure before it. A folder `enable` would refuse starts nothing, with a
failed record that says why, as a changed one has without `--follow`; one a
link now leads to starts nothing either. What it watches stays as it was
when it was enabled.

- **It asks first.** `enable --follow` says that whoever can write the
  folder decides what runs, as the user, and enables only with `--yes`.
- **No folder a grant of artidir's reaches is followed**
  ([`capabilities.md` §1](../spec/capabilities.md#1-model)): one that is an
  app, lies in one, or holds one, which an agent or a device may be allowed
  to change, or one that holds a `data/` folder, which an agent may be
  allowed to add files to. Whether it is one is asked at `enable` and again
  each time it is taken. A folder above it whose `arti.json` cannot be read
  counts as an app.
- **`enable` without `--follow` ends it.**

What it does not hold: a program or a sync tool that writes the disk as
the user changes what runs.

## Its folder

`~/Library/Application Support/artidir-run/` on a Mac,
`$XDG_CONFIG_HOME/artidir-run/` or `~/.config/artidir-run/` on Linux:

| File | Holds |
|---|---|
| `agents.json` | The list: each agent's folder, Ref, rhythm, gap, digest, and outboxes. Only the commands write it; one it cannot read starts nothing and is never written over. |
| `agents.lock` | The list's lock. |
| `status.json` | The service's own: each agent's last start and last refusal, for `status`, and what it last took of a folder that is followed. |
| `serve.lock` | Held by the one service that runs. |
| `copies/<id>/<name>/` | The copy of each agent on the list that its runs execute, by the id of its enabling and its folder's name, and for one that follows its folder the copy last taken, by an id of its own; owner-only. Beside it, `.held`, which each of its runs holds. |
| `logs/` | What each agent's runs print, one file per agent, started anew past a mebibyte. |
| `serve.log` | What the installed service prints. |

## `status --json`

```jsonc
{
  "reportVersion": 1,
  "tool": { "name": "artidir-run", "version": "0.1.0" },
  "service": { "installed": true, "running": true },
  "list": null,                       // why the list cannot be read, while it cannot
  "agents": [{
    "name": "desk-worker",
    "ref": "main:agents/desk-worker",
    "every": "PT1H",                  // null without --every
    "gapSeconds": 10,
    "enabled": "2026-12-19T10:15:00Z",
    "follows": false,                 // enabled with --follow
    "taken": null,                    // { at, changes }: what it last took of a folder it follows
    "state": "ready",                 // changed, copy_changed, unreadable, gone, or not_whole
    "changes": null,                  // what changed, when it did; in a folder it follows, what the next start takes
    "cardDiffers": false,
    "watches": [{ "ref": "main:apps/desk/data/outbox", "moved": false }],
    "notWatched": [{ "ref": "other:apps/far/data/outbox", "why": "another_source", "note": "…" }],
    "lastStart": { "at": "2026-12-19T11:15:00Z", "by": "rhythm" },  // rhythm, outbox, or start
    "next": "2026-12-19T12:15:00Z",
    "running": false,                 // a run of this copy holds it, whatever service started it
    "held": null,
    "lastRefusal": null               // { at, why, note }; why: changed, copy_changed, unreadable, gone, or not_started
  }]
}
```

It names no path: agents by their Ref, outboxes by theirs.

## Environment

The places it uses are read once, in `src/main.rs`, and given to the
commands as values; the tests give their own.

| Variable | Names |
|---|---|
| `ARTIDIR_RUN_HOME` | Its folder, in place of the platform's. |
| `ARTIDIR` | The `artidir` program it asks, in place of the first found in `~/.local/bin`, `/usr/local/bin`, `/opt/homebrew/bin`, `/usr/bin`, `/bin`, the Mac app, and `PATH`. |
| `ARTIDIR_RUN_SERVICE_DIR` | Where `install` writes the service's file, in place of `~/Library/LaunchAgents` or `~/.config/systemd/user`. |
| `ARTIDIR_RUN_SERVICE_MANAGER` | The program `install` and `uninstall` run, in place of `launchctl` or `systemctl`; the plan they show names it. |
| `ARTIDIR_STATE_DIR`, `ARTIDIR_WORKSPACE` | Passed to every run, as `artidir` reads them. |

`install` gives the service `ARTIDIR_RUN_HOME`, `ARTIDIR`,
`ARTIDIR_STATE_DIR`, and `ARTIDIR_WORKSPACE`, as it was given them, and
refuses, changing nothing, a value or a path that is not UTF-8 or holds
a control character, which the service's file cannot carry as it is.

## Tests

`cargo test -p artidir-run`. Each test works in scratch folders, with the
environment cleared and each variable above set to one of them; the
service manager is a script that records its arguments, and `artidir` is
[`tests/standin/artidir`](tests/standin/artidir), which a test of the
skill (`hosts/cli/tests/skills/run_standin.rs`) holds to the real
command. The skill's worked examples run from a copy laid out as the
companion lays one out (`kept_copy` in `hosts/cli/tests/skills/main.rs`),
and [`tests/copy.rs`](tests/copy.rs) holds the companion's copy to that
shape. The service is driven a look at a time, at times the test names,
so no test waits for a rhythm or a gap. No test installs a service, runs
`launchctl` or `systemctl`, or reads the user's own folders.
