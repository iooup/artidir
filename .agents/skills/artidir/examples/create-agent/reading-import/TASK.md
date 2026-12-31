# Reading import

Adds the books the user lists in a spreadsheet to their reading list. Made
from artidir's script-importer template; the runner is `run/run.sh`.

| | |
|---|---|
| Fills | `main:apps/reading/data/board.json`, the Reading list app's board |
| Takes | Each CSV put in `state/inbox/`, with a header and a `title` column |
| Adds | Each title not on the board yet, as a card on the To read shelf, keeping every card already there |
| Runs | `run/run.sh`, every hour |
| Records | Each run in `runs/`, which artidir's Agents section shows |

## Rules

- It writes only `main:apps/reading/data/board.json`, through
  `artidir put … --base`, so a change the user made meanwhile is never
  lost: on a conflict it reads again and merges again.
- A merged input moves to `state/done/` and is never merged twice.
- It reaches no network and runs no model.

It writes only when a file waits in `state/inbox/`, so its card gives no
`expect`: it works on request, and its runs show that it is alive.
