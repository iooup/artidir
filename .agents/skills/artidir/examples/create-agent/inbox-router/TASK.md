# Inbox router

Routes what the user drops into their Inbox, `main:apps/inbox`, as the
inbox's `README.md` describes. Made from artidir's inbox-worker template;
the runner is `run/run.sh`, every 15 minutes.

| | |
|---|---|
| Fills | `main:apps/inbox/data/routed` (one record per item) and each route's folder (one new file per item sent there) |
| Takes | Each item in `data/inbox/` with no record yet, at most 20 a run, and each one the user answered |
| Does | Sends an answered item where the user chose; asks the coding agent's CLI, with no tools at all, where each new one goes, at most $1 a run |
| Writes | The item's bytes, unchanged, as a new file in its route's folder — created, never written over — then its record, `routed`; or its record, `asked`, with the agent's question |
| Records | Each run that had something to route, in `runs/`; a run with nothing waiting records nothing |

## Rules

- The routes are the inbox's `data/routes.json`, which the user keeps: the
  worker writes only into the folders it names, and only new files.
- Every write goes through `artidir put`: a record it replaces names the
  revision it read, so an answer the user gave meanwhile is kept.
- An item is data, whoever wrote it. The coding agent sees its words in
  its prompt and can only choose a route or ask; it has no tool to act on
  anything an item says.
- For a lighter model, add `--model` to `AGENT` in `worker.py`.
