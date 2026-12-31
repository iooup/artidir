# Tracker

What this app is for, in a sentence or two. artidir shows this section as
the app's brief, so whoever makes it writes it here.

## Data

| File | Holds |
|---|---|
| `data/habits.json` | `{ "version": 1, "habits": [{ "id", "name" }] }`, in the order shown; checked by `schemas/habits.v1.json` |
| `data/log/YYYY-MM-DD.json` | One file per local date: `{ "version": 1, "date", "done": [<habit id>] }`, checked by `schemas/day.v1.json`. The page shows the last seven days, and each habit's streak in them, from these files. A script can mark a habit by writing that day's file. |
| `data/inbox/*` | Files anyone may drop in — a phone Shortcut, a script, or text the user sends from artidir's windows, which `arti.json` names in `inbox`. Each non-empty line names a habit kept today (a new name adds the habit), and the file is removed once today is saved. |

## Changing it

Keep this README's first section, the brief, true to what the app is for,
the app in one file, one log file per day, and the schemas in step with
the data. Run `artidir check --strict` on this folder, then `artidir open`
and `artidir logs` to see it run.
