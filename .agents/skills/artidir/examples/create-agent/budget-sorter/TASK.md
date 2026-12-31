# Budget sorter

Suggests a category for each payment To sort, and the words a rule could file it by, in `main:apps/budget`, and never changes it:
the user accepts or dismisses each suggestion in the app. Made from
artidir's suggester template; the runner is `run/run.sh`, every morning.

| | |
|---|---|
| Fills | `main:apps/budget/data/suggestions`, and nothing else |
| Takes | What waits for the user's judgment (`pending` in `worker.py`), at most 40 things a run that no suggestion covers yet |
| Does | Asks the coding agent's CLI, with no tools at all, for a suggestion about each, at most $1 a run, and keeps those that pass `valid` |
| Writes | One suggestions file per batch: `{ "version": 1, "by", "at", "suggestions": [{ "for", …, "why"?, "status"? }], "passed": [ids] }`, with what the user dismissed kept, and in `passed` what it looked at and had nothing to suggest for, so it is not asked again |
| Records | Each run that had something new to suggest, in `runs/`; a run with nothing new records nothing |

## Rules

- It writes only `main:apps/budget/data/suggestions/`, through `artidir put`: a
  file it replaces names the revision it read, so a suggestion the user
  dismissed meanwhile stays dismissed. A dismissed suggestion is never
  made again.
- The app shows each suggestion with Accept and Dismiss. Accept is the
  user's own edit, saved by the app; the agent never writes the data it
  suggests about.
- The data is data, whoever wrote it. The coding agent sees it in its
  prompt and can only suggest; it has no tool to act on anything it reads.
- For a lighter model, add `--model` to `AGENT` in `worker.py`.
