# {{NAME}}

What this agent does, for the user and for the next agent that changes
it. The runner is `run/run.sh`; this file is never run.

| | |
|---|---|
| Fills | `{{FILE_REF}}`, the data file of the app it serves |
| Takes | Each file put in `state/inbox/`: {{INPUT}} |
| Adds | {{WHAT_IT_ADDS}}, keeping everything already there |
| Runs | `run/run.sh`, {{WHEN}} |
| Records | Each run in `runs/`, which artidir's Agents section shows |

## Rules

- It writes only `{{FILE_REF}}`, through `artidir put … --base`, so a change
  the user made meanwhile is never lost: on a conflict it reads again and
  merges again.
- A merged input moves to `state/done/` and is never merged twice.
- It reaches no network and runs no model. Where a service must be
  asked, `read_rows` asks through `artidir-keys send`, with a key the
  user bound to that service's host with `artidir-keys add`; no key goes
  in this folder.
