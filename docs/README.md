# Documentation map

Each contract or topic has exactly one owner. Other documents link to the
owner instead of restating it.

| Topic | Owner |
|---|---|
| Invariants, containers, layering, flows, budgets | [`ARCHITECTURE.md`](../ARCHITECTURE.md) |
| The public site: the first page, the downloads, the Mac app, the iPhone app, Linux, safety, the gallery, and the guide, in English and in Arabic. It restates and owns nothing, so the owners in this table win where it differs | [`site/README.md`](site/README.md) |
| What an agent reads to explain artidir to a person, set it up with them, or find what is wrong; the site serves it at `/agent-guide.md`, and the Start page gives the sentence that sends an agent to it; it restates and owns nothing, so the owners in this table win where it differs | [`agent-guide.md`](agent-guide.md) |
| Formats, API, bridge, rendering, events, CLI, MCP, limits, compatibility | [`spec/`](../spec/README.md) |
| The guest client as an app's author uses it: each member of `window.artidir`, the revision and conflict rules, the reporter, the module, and the house style; the skill's `references/client.md` is generated from it, and [`spec/bridge.md`](../spec/bridge.md) wins where they differ | [`kit/client.md`](../kit/client.md) |
| The guide to writing an app that `artidir contract` prints, by its sections, with the templates, icons, and limits, for an agent to read first: what every app needs first — its three rules, the client, the manifest, what fails in the sandbox, checking — then what only some apps do, an agent that fills an app, and a notebook; [`spec/`](../spec/README.md) wins where they differ | [`core/src/guest/guide.md`](../core/src/guest/guide.md) |
| Conformance case format | [`spec/conformance.md`](../spec/conformance.md); cases in [`conformance/`](../conformance/README.md) |
| Why a decision was made, and what was rejected | [`decisions.md`](decisions.md) |
| What is built, what comes next, evidence-gated work | [`ROADMAP.md`](../ROADMAP.md) |
| How to work here, verification, handoff | [`AGENTS.md`](../AGENTS.md) |
| How a person brings a change, from an issue to a merge; it restates and owns nothing, so [`AGENTS.md`](../AGENTS.md) wins where it differs | [`CONTRIBUTING.md`](../CONTRIBUTING.md) |
| What a review looks for, and what holds a landing back | [`REVIEW.md`](../REVIEW.md) |
| Product purpose, users, principles, non-goals | [`vision.md`](vision.md) |
| Vocabulary | [`glossary.md`](glossary.md) |
| Threat model and security checklist | [`security.md`](security.md); how to report a vulnerability, in [`SECURITY.md`](../SECURITY.md) |
| A machine with no window — a server and a phone: `artidir device` and `artidir serve` in order, and a service unit to copy; [`spec/cli.md`](../spec/cli.md) wins where they differ | [`server.md`](server.md) |
| Allowed dependencies and pins | [`dependencies.md`](dependencies.md) |
| Measured performance and how to reproduce it | [`performance.md`](performance.md) |
| What each surface of the desktop window shows — sidebar, toolbar, Home, library, inspector, pages, settings | [`window.md`](window.md) |
| Where each surface of the desktop window is built, the names of the constants that size it, what the Mac app may build on, and the decisions about its own build | The Mac app's own documents, in the apps' repository |
| How a release reaches a user and is updated: where it is public, the disk image and the cask, the line that installs it on Linux, what the window says after an update, and the Mac app's updater | [`releases.md`](releases.md) |
| The core's license, MIT OR Apache-2.0: what carries it, and whom its copyright line names | [`README.md`](../README.md#license), [decision 44](decisions.md#44-license) |
| The commands of `artidir-run` and `artidir-keys`, and the rules each keeps | [`run/README.md`](../run/README.md), [`keys/README.md`](../keys/README.md) |
| Per-component orientation | `core/README.md`, `hosts/*/README.md`, `kit/README.md`, `clients/swift/README.md`, `run/README.md`, `keys/README.md`, `query/README.md`, `templates/README.md`, `examples/README.md`, `docs/site/README.md`, `xtask/unicode/README.md` |
| The third-party notices of the `artidir` program's crates, and the license texts kept for the crates that ship none; a window keeps its own beside its code | [`xtask/notices/`](../xtask/notices/README.md) |
| The agent skill, `artidir`, whose `SKILL.md` routes each request to its task | [`.agents/skills/artidir/`](../.agents/skills/artidir/SKILL.md), whose references `cargo xtask gen` writes from their sources with each source's SHA-256 (`xtask/src/skills.rs`) |

Rules:

- A new document needs a row here.
- [`script/docs_check.py`](../script/docs_check.py) checks links, anchors,
  examples, and the conformance corpus, and its opening comment lists every
  check. It does not hold the documents to these rules: a missing row, or a
  contract with two owners, is for a reader to find.
