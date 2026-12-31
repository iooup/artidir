# Notebook

What this notebook is for, in a sentence or two. artidir shows this section
as the app's brief, and the notebook shows it above its files, so whoever
makes it writes it here.

## Data

| File | Holds |
|---|---|
| `data/notes/YYYY-MM-DD-title.md` | A note in Markdown, named by the day it was written; New note makes one |
| `data/**` | What an agent adds, each file named by its day: Markdown and text are read in the notebook, JSON shows as it is, and a page (`.html`) opens in a tab of its own |

The notebook lists every file in `data/` under its day, newest first: the
day its name begins with, else the day it was last written.

## Changing it

Keep this README's first section, the brief, true to what the notebook is
for, and one file for each note or page: other tools read and write them
too. An agent adds a file with `artidir put --create --by <its name>`, so
history keeps it and names who wrote it. Run `artidir check --strict` on
this folder, then `artidir open` and `artidir logs` to see it run.
