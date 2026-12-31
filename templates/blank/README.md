# Blank

What this app is for, in a sentence or two. artidir shows this section as
the app's brief, so whoever makes it writes it here.

## Data

| File | Holds |
|---|---|
| `data/state.json` | `{ "version": 1, "count": <integer> }`, the one file `app.html` reads and saves through `window.artidir`, the client artidir injects; checked by `schemas/state.v1.json` |

## Changing it

Keep this README's first section, the brief, true to what the app is for.
Keep the app in one file: no other scripts, styles, or network. Keep what it
remembers in `data/`, and map each JSON file to a schema in `arti.json`.
Run `artidir check --strict` on this folder, open the app with `artidir open`,
and read what it reported with `artidir logs`.
