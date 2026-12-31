# Board

What this app is for, in a sentence or two. artidir shows this section as
the app's brief, so whoever makes it writes it here.

## Data

| File | Holds |
|---|---|
| `data/board.json` | `{ "version": 1, "values", "columns": [{ "id", "title", "cards": [{ "id", "title" }] }] }`, columns in order and cards top to bottom; checked by `schemas/board.v1.json`. It starts with Next, Doing, and Done, and the arrows move a card from one column to the next. Rename or add columns by editing it. `values` is what the app's icon is drawn from, a bar for each of the last four columns: its share of the cards, from 0 to 1. The page writes it at every save, and so does whoever else writes this file. |

## Changing it

Keep this README's first section, the brief, true to what the app is for,
the app in one file, what it remembers in `data/`, and the schema in step
with the data. Run `artidir check --strict` on this folder, then
`artidir open` and `artidir logs` to see it run.
