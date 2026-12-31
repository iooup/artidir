# Journal

What this app is for, in a sentence or two. artidir shows this section as
the app's brief, so whoever makes it writes it here.

## Data

| File | Holds |
|---|---|
| `data/entries/YYYY-MM-DD.md` | The entry for that local date, as plain Markdown that any editor reads; the page saves it as it is written |
| `data/inbox/*` | Files anyone may drop in — a phone Shortcut, a script, or text the user sends from artidir's windows, which `arti.json` names in `inbox`. Each non-empty line joins today's entry as its own paragraph, and the file is removed once the entry is saved. |

## Changing it

Keep this README's first section, the brief, true to what the app is for,
the app in one file, and one entry per file: other tools read and write
them too. Run `artidir check --strict` on this folder, then `artidir open`
and `artidir logs` to see it run.
