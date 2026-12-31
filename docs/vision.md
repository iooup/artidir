# Vision

## Problem

Agents now make things for people every day: reports, dashboards, notes,
data, and small HTML tools. That output has no home. A coding agent writes a
report into whatever folder it worked in; a chat makes a canvas inside one
conversation; a hosted artifact lives on its vendor's site. Nothing gathers
this output, runs it safely, keeps its data, and lets another agent carry the
work on.

Building got cheap; keeping became the hard part. A model makes a small tool
in a minute, but the tool still needs somewhere to live, a save that lasts —
a page opened in a browser loses what it stores there — and a way to undo
the agent's change that broke it. Personal tools that live inside someone
else's service or inside one app's database are hard to move, hard to
inspect, and closed to the agents that now write and use them.

## Product

**artidir is the home for what your agents make.** Agents make it; artidir keeps
it — runs it, saves it, undoes it.

A folder with `app.html` becomes an app: rendered safely, its data saved
honestly as ordinary files in its `data/` folder, what each change
through artidir replaced kept in an undo history, and reachable by the user, by
coding agents, and by chat
agents — without accounts or sync services, and with no database of
artidir's own. Ordinary files are
the means, not the pitch: artidir is not a file manager, and it does not
compete with the Finder on moving, renaming, or tagging files.

artidir is neutral among agents. It embeds no agent, model, or chat; agents
from any vendor come to it from outside, through the CLI and MCP
([decision 11](decisions.md#11-refused)), so one vendor's agent can carry
on what another's began.

An app starts with one sentence in a chat, and it is the user's: its files
stay on the user's disk, work offline, and open in any editor, and what a
change through artidir replaced can be put back; any agent or script, from any
vendor, can fill
its `data/` from outside on its own schedule; the same app runs in every
client that speaks MCP Apps; and its authority has a fixed ceiling —
its own folder, its `data/`, and what the user granted it beyond them, such
as a folder, a database, or a network host — however an agent changes its
code.

Against an HTML file opened in a browser it adds what the browser cannot do
safely: save to disk, keep an undo history, and run code an agent wrote
inside a boundary.

## Users

| User | What they need |
|---|---|
| The owner (single power user) | Open, use, and keep personal tools every day; trust that files stay theirs |
| Coding agents (Claude Code, Codex, Pi, …) | A contract they can read (`artidir contract`), templates, a checker, and the app's own error log (`artidir logs`) — so the tools they build work the first time and get fixed when they break |
| Chat agents (Claude, ChatGPT, VS Code, Cursor) | Structured access to what the user shows them, the ability to show the user's own apps inside the conversation, and to create and change apps — and see why they fail — when the user lets them |
| External producers (scripts, scheduled jobs, cloud agents writing to git) | A stable file contract (an app's `data/` plus its schemas) to write into, and a card by which the Agents section shows them and whether they are on time ([decision 33](decisions.md#33-agents-and-their-cards)) |

## Principles

1. **Disk is the truth; every host is a lens.**
2. **Consent is explicit and narrow.** Mounting grants; text never does.
3. **The artifact owns its identity.** The shell frames; it does not restyle.
4. **Small core, open edges.** What the core refuses, artifacts and external
   tools can still do.
5. **Evidence before generality.** The format grows from artifacts in daily
   use, not from hypothetical ones.
6. **Neutral among agents.** artidir serves every agent through open
   protocols and favors none; it embeds no agent of its own.

## Non-goals

Collaboration in real time, hosting for other people, a marketplace, a file
manager that competes with the Finder on file operations, and anything in
[decision 11](decisions.md#11-refused).
