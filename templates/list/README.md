# List

What this app is for, in a sentence or two. artidir shows this section as
the app's brief, so whoever makes it writes it here.

## Data

| File | Holds |
|---|---|
| `data/items.json` | `{ "version": 1, "values", "items": [{ "id", "text", "done" }] }`, in the order shown; checked by `schemas/items.v1.json`. Ticking an item sets its `done`, and Clear done removes the done ones. `values` is what the app's icon is drawn from, a square for each of the last 16 items: 1 when it is done, `null` until then. The page writes it at every save, and so does whoever else writes this file. |
| `data/inbox/*` | Files anyone may drop in — a phone Shortcut, a script, or text the user sends from artidir's windows, which `arti.json` names in `inbox`. Each non-empty line becomes an item (a leading `- ` or `- [ ] ` is dropped), and the file is removed once the list is saved. |

## Changing it

Keep this README's first section, the brief, true to what the app is for,
the app in one file, what it remembers in `data/`, and the schema in step
with the data. Run `artidir check --strict` on this folder, then
`artidir open` and `artidir logs` to see it run.
