# artidir

**The home for what your agents make.**

![The first page of artidir.com: a journal open in artidir's window on a Mac, beside its other apps, and on an iPhone](docs/site/assets/share-en.jpg)

Your agents make reports, boards, and small tools. artidir keeps them in one
folder on your Mac, opens each one as an app, and keeps what each change
through it replaced, so you can undo it.

They are ordinary files, and any agent or script can write them. artidir
holds no AI model and schedules no agent: bring your own.

See it at [artidir.com](https://artidir.com).

## How it differs from a web app

![Web apps and artidir apps, side by side. Three web apps each have a page, access rules, tables, and a deploy, on a server or a platform that stays on. Three artidir apps are three folders, each with app.html and data/, on one core. The picture compares how each runs, is built, scales, and is maintained, and its size.](docs/compare.svg)

An artidir app is a folder: one HTML page, and its data in plain files beside
it. What a web app sets up for itself, such as saving, history, and
permissions, is in one core that every app shares. The format is open, and
[`spec/format.md`](spec/format.md) defines it, so any agent can write an app.

The web app here is one that keeps its data on a server. It suits you better
when others should open the app by a link, or when the work is done on a
server. The size of a template is measured; the rest is what is usual.
[The guide](https://artidir.com/compare) has the full comparison.

## Get artidir

- **Mac**: [download it](https://artidir.com/download). It runs on macOS 15
  or later, on Apple silicon, and updates itself once you agree.
- **iPhone and iPad**: through TestFlight, from
  [its page](https://artidir.com/iphone). It opens what is on your Mac or
  your server.
- **A Linux server**, with no window: this line installs the programs, and
  the same line updates them. [Its page](https://artidir.com/linux) has the
  steps after it.

  ```sh
  curl -fsSL https://releases.artidir.com/install.sh | sh
  ```

## Status

This repository is what every window is built on: the app format, the Rust
core, the `artidir` command, the MCP host, the guest kit, the templates, and
the agent skill. All of them are implemented. The Mac app and the iPhone app
live in a repository of their own, which is not public yet
([decision 42](docs/decisions.md#42-repositories)).
[`ROADMAP.md`](ROADMAP.md) says what is built and what comes next.

## Try the command

The Mac app installs `artidir` from Settings › General, and the line for
Linux puts it in `~/.local/bin`. To build it instead, with
[Rust](https://rustup.rs) installed, from a clone of this repository:

```sh
cargo install --locked --path hosts/cli
```

Then make an app from a template, and write its data as a script would:

```sh
mkdir -p ~/ArtidirSpace/apps && cd ~/ArtidirSpace/apps
artidir scaffold dashboard health    # a working app, in a folder of its own
artidir check health                 # says what would fail in it
echo '{ "version": 1, "label": "Steps", "value": 8200 }' |
  artidir put health/data/metrics/steps.json --create
artidir get health/data/metrics/steps.json
```

`~/ArtidirSpace` is the workspace, unless you chose another. `put` refuses
data that breaks the app's schema, and `--create` never overwrites a file.

To have an agent build an app, give it `artidir contract`, which prints what
it needs to know. To let a chat read and show your apps, connect it over MCP
([`hosts/mcp`](hosts/mcp/README.md)). Every command is in
[`spec/cli.md`](spec/cli.md).

## Start here

| If you are | Read |
|---|---|
| Helping a person use artidir | [`docs/agent-guide.md`](docs/agent-guide.md) |
| An agent about to implement | [`AGENTS.md`](AGENTS.md), then [`ROADMAP.md`](ROADMAP.md), then the spec files the task names |
| Reviewing the design | [The design in one table](ARCHITECTURE.md#the-design-in-one-table), the rest of [`ARCHITECTURE.md`](ARCHITECTURE.md), then [`docs/decisions.md`](docs/decisions.md) |
| Looking for a contract | [`spec/`](spec/README.md) — the normative source for every wire, file, and API shape |
| Designing a window | [`docs/window.md`](docs/window.md), and the contracts in [`spec/rendering.md`](spec/rendering.md) and [`spec/bridge.md`](spec/bridge.md) |
| Asking "why not X?" | [Refused](docs/decisions.md#11-refused) and [`docs/vision.md`](docs/vision.md) |
| Bringing a change | [`CONTRIBUTING.md`](CONTRIBUTING.md) |
| Reporting a vulnerability | [`SECURITY.md`](SECURITY.md) |

The full document map and ownership rules are in
[`docs/README.md`](docs/README.md).

## Repository layout

```text
artidir/
├── ARCHITECTURE.md      structure, invariants, flows (owner of the system shape)
├── ROADMAP.md           what is built, what comes next, evidence-gated work
├── AGENTS.md            how to work in this repository (CLAUDE.md imports it)
├── CONTRIBUTING.md      how a person brings a change, from an issue to a merge
├── SECURITY.md          how to report a vulnerability, and what is outside the boundary
├── spec/                normative contracts + JSON Schemas + examples
├── conformance/         executable cases every host must pass, with fixtures
├── docs/                vision, glossary, security, dependencies, decisions, the window, the site
├── base/                Rust crate artidir-base: what the core and its companions share, which grants nothing
├── fs/                  Rust crate artidir-fs: the secure roots, symlink-safe
├── core/                Rust core crate artidir-core
├── hosts/               cli · mcp · channel (the core helper channel's service)
├── run/                 artidir-run, the companion that starts the agents the user enabled
├── keys/                artidir-keys, the companion that sends a request with a key the user bound
├── query/               artidir-query, which runs one read-only statement on a database an app reads
├── kit/                 @artidir/client guest library and optional house style
├── clients/             the API's Swift client, generated; a Swift window compiles a checked copy
├── templates/           the apps artidir scaffold and arti_create_app start from
├── examples/            seed apps shipped into the workspace
├── Casks/               the Mac app's Homebrew cask, which makes this repository a tap
├── .agents/skills/      the artidir agent skill; SKILL.md routes each request to its task
├── xtask/               code generation and repository checks, and the license texts the notices keep (development only)
└── script/              verify.sh, linux.sh, linux-release.sh, install.sh,
                         docs_check.py, and site.py
```

## Set up a machine

Clone this repository, install the tools in
[`AGENTS.md` § Environment](AGENTS.md#environment), and run the gate.

## Verify

```bash
script/verify.sh
```

It runs every check of this repository that the machine can run.
`script/verify.sh checks` runs the same, and `script/verify.sh docs` the
documentation and corpus checks alone. `script/linux.sh` runs the checks
on Linux, in a container on a Mac. Each check's result is its own exit
code.

The checks run on the maintainer's Mac, not on the Git host
([`AGENTS.md`](AGENTS.md#verification)): a change
from outside is checked there, with `script/verify.sh` and
`script/linux.sh`, before it is merged.

## Contributing

An idea starts as an issue. [`CONTRIBUTING.md`](CONTRIBUTING.md) is the way
from there to a merged change.

For a question, write to contact@artidir.com. The maintainer is on X as
[@iooupx](https://x.com/iooupx).

## License

artidir is licensed under either of the [MIT license](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option. A
contribution is taken under the same two licenses, with no other terms. The
templates and examples carry them too, so an app made from one keeps the
notice. Neither license grants the name artidir or its mark.
