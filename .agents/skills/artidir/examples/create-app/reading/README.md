# Reading

A reading list: the books you want to read, the ones you are reading, and
the ones you have read. Add a book to a shelf with Return and move it
along with the arrows.

## Data

| File | Holds |
|---|---|
| `data/board.json` | `{ "version": 1, "values", "columns": [{ "id", "title", "cards": [{ "id", "title" }] }] }`: the shelves in order — `to-read`, `reading`, `read` — and each shelf's books top to bottom, a book's `title` as it was typed; checked by `schemas/board.v1.json`. Rename or add shelves by editing it. `values` lights the app's icon, a book for each of the first three shelves: its share of the books, from 0 to 1. The page writes it at every save, and so does whoever else writes this file. |

## Changing it

Keep the app in one file, keep what it remembers in `data/`, and keep the
schema in step with the data. Run `artidir check --strict` on this folder,
then `artidir open` and `artidir logs` to see it run.
