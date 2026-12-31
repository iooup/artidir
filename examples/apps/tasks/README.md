# Tasks

The week's tasks, from Next through Doing to Done: a board to move them
along, a list to see them all at once, and a checklist inside any task that
has steps. Search finds a task by its title, notes, tags, or checklist.

## Data

| File | Holds |
|---|---|
| `data/board.json` | `{ "version": 1, "columns": [{ "id", "title" }], "tasks": [{ "id", "title", "column", "notes"?, "tags"?, "checklist"?: [{ "text", "done" }], "created"? }] }`. Columns in order; each task names its column by id and sits among that column's tasks in array order. Tasks in the column `done`, or in the last column, count as done. Checked by `schemas/board.v1.json`. |
| `data/inbox/*` | Files anyone may drop in — a phone Shortcut, a script, or text the user sends from artidir's windows, which `arti.json` names in `inbox`. Each non-empty line becomes a task in the first column (a leading `- ` or `- [ ] ` is dropped), and the file is removed once the tasks are saved. |

Rename or add columns by editing `columns`; a task whose column is gone
stays in the file and shows again when its column comes back.

## Changing it

Keep the app in one file, keep what it remembers in `data/`, and keep the
schema in step with the data. It needs no network, so it runs the same in
the artidir app and in an MCP Apps host such as Claude. Run
`artidir check --strict` on this folder, then `artidir open` and `artidir logs`
to see it run.
