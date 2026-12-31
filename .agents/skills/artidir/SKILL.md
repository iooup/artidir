---
name: artidir
description: Build, change, and fix the apps in an artidir workspace, and describe the agents that fill them. Use for any request that names artidir or an app in its workspace (a folder with app.html) — a new tool, tracker, list, board, journal, log, or dashboard, or a notebook of studies, notes, or reports that keep growing; an app's icon; a change to an app without losing its data; an app that is broken, blank, or lost a change; an agent, routine, or script that keeps an app's data up to date, including the prompts artidir's Agents section copies; one file to keep as an artifact in artidir — a page, a diagram, a picture, a video — from any project or none, or a list of the artifacts kept.
---

# artidir

An artidir app is a folder with an `app.html`, in the workspace's `apps/`
(`~/ArtidirSpace` unless the user chose another). artidir runs the page in a
sandbox and injects a client, `window.artidir`, through which the page reads
its own folder and saves into its `data/`. An agent that fills an app from
outside describes itself in a card, `agents/<name>/arti.json`. A single file
made to be kept, an artifact, goes in the workspace's `artifacts/`.

This skill holds one file per task. Choose the task the request asks for,
read its file whole, and follow its rules and steps. Each file also says
what to do where artidir is an MCP server rather than a command.

## Choose the task

| The request | Task |
|---|---|
| A new tool, tracker, list, board, journal, log, or dashboard; a control room of every app's questions; "an app that …" | [create-app.md](create-app.md) |
| Studies, notes, or reports that keep growing, for a person to read — a page for each product, a review each week — in a new notebook or added to one | [create-app.md § Documents that grow](create-app.md#documents-that-grow) |
| A page made elsewhere — saved from a chat, published, another tool's export — to run in artidir | [import-page.md](import-page.md) |
| One file to keep, whole by itself — a page, a diagram, a picture, a video — "save it as an artifact"; or what artifacts are kept | [save-artifact.md](save-artifact.md) |
| A feature, a field, a view, a look, or an icon for an app that exists | [change-app.md](change-app.md) |
| An app that shows nothing, a button that does nothing, a change that was not saved; a count of reports on an app | [fix-app.md](fix-app.md) |
| An agent, a routine, or a script that writes an app's data; a prompt from artidir to describe an agent or to record its runs | [create-agent.md](create-agent.md) |
| A prompt from artidir about an agent that is late, whose last run failed, or that wrote data its app cannot use; changing when an agent runs, pausing it, or removing it | [fix-agent.md](fix-agent.md) |

- When the request may be about an app that already exists, list the
  workspace's `apps/`: changing the app that is there is change-app. Ask
  when it is unclear which the user means.
- An app that is broken and should also change is fixed first, then
  changed.
- Documents that grow, for a person to read, go in a notebook, an app made
  from the `notebook` template; data a page computes its views from goes
  in an app made from the template closest to it.
- A page that only shows something is an artifact; one that remembers what
  the user does in it is an app.
- An app and the agent that fills it is create-app, whose last step hands
  over to create-agent.
- When no task fits, such as a question about artidir itself, answer from
  `artidir contract` (`arti_contract` in a chat) and change nothing.

## Report

Name the task you followed, then report as its file says.
