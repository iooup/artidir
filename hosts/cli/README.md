# hosts/cli

The `artidir` binary crate. Contract: [`spec/cli.md`](../../spec/cli.md).

- The contract holds the rules of each verb. What follows is about the code.
- `core_stdio.rs` is the desktop app's core helper. `device.rs` starts one of
  its own and owns its input, and so is the shell of that helper.
- `core_listen.rs` is the device listener
  ([`spec/api.md` §1](../../spec/api.md#1-transport-neutral-envelope),
  [decision 40](../../docs/decisions.md#40-devices)). It serves a device on
  the channel of [`hosts/channel`](../channel/README.md), plain or over TLS
  with the same lines (`core_listen/wire.rs`), and its tests run over both.
  `listener_key.rs` holds the machine's own key, which `devices.add` and
  `devices.renew` name through `core --stdio`.
- `serve.rs` runs that listener where no desktop app runs
  ([`docs/server.md`](../../docs/server.md)).
- `mcp` starts the MCP host from [`hosts/mcp`](../mcp/README.md).
- Reports are versioned and path-free; goldens live in `testdata/golden/`
  (`insta`; review a change with `INSTA_UPDATE=always cargo test -p artidir`
  and read the diff before committing it). A golden holds what insta
  writes: no `assertion_line`, which only a `.snap.new` carries for review.
- `ThirdPartyNotices.txt` lists every crate the binary links, with its
  license texts. `cargo xtask gen` writes it from `Cargo.lock`
  ([`xtask/notices/`](../../xtask/notices/README.md)), and whatever ships
  the binary carries it.
- `ARTIDIR_STATE_DIR` and `ARTIDIR_WORKSPACE` point a run at another machine
  state and workspace. The tests here set both, so that none touches the
  user's own.

## Recipes

These use only the verbs of [`spec/cli.md`](../../spec/cli.md); a Ref keeps
them working wherever the workspace lives.

- **Quick capture.** A Shortcut, Raycast script, or Alfred workflow adds a
  task without opening the app, one file per capture so it never conflicts:
  `printf '%s\n' "$text" | artidir put "main:apps/tasks/data/inbox/$(date +%Y%m%d-%H%M%S).txt" --create`.
- **From the phone.** With the workspace in a synced folder, a phone
  Shortcut saves a file into an app's `data/inbox/`. artidir on the Mac sees an
  ordinary external change, and templates that capture pick the file up.
- **Scheduled producers.** A `launchd` job writes one file per record
  (`data/runs/<date>.json`) with `put --create`. To change a single file, it
  reads with `artidir get --json`, edits with `jq`, and writes with
  `put --base <revision>`, retrying on `conflict`. A card,
  `agents/<name>/arti.json`, shows the job in the desktop's Agents section
  and says whether it is on time
  ([`spec/format.md` §3.1](../../spec/format.md#31-agent-cards)).
- **Answering an app's outbox.** A worker loops `artidir take --json --
  <app>` until it exits 1 with `not_found`, does what the file's `kind`
  asks by a table of its own, and says what became of it with `artidir
  settle -- <app> <id> done`, the id after `--`, since it comes from a
  file. Each file is taken once, by one taker; `busy` means other writers
  kept the receipts changing, and the verb is run again in a moment. A run
  that stopped is ended `unknown` by the worker's next start. The skill's `outbox-worker`
  template is one.
- **Open from anywhere.** `artidir open main:apps/tasks`, or a link to
  `artidir://open/main:apps/tasks` in a note, a Shortcut, or a Spotlight
  action.
