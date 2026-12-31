# templates

The apps `artidir scaffold` and `app.create` (an agent's `arti_create_app`)
start from ([`spec/cli.md` §1](../spec/cli.md#1-verbs),
[`spec/api.md` §3](../spec/api.md#3-methods)). The core embeds each
folder here as it is; a test fails when the embedded files and these differ.

Each template is a working app built from a routine someone has: one
self-contained `app.html` on the injected client (`window.artidir`), its data
in `data/` with a schema for each JSON file, and a short `README.md` that
tells agents what each data file holds. The README's first section is the
new app's brief, which artidir shows in its inspector
([decision 36](../docs/decisions.md#36-apps-and-files)): each
template leaves a placeholder there for whoever makes the app, so what the
template itself is for is said here.

| Template | Routine | Data |
|---|---|---|
| `blank` | A starting point | one number in `data/state.json` |
| `list` | A checklist for a routine you repeat: groceries, packing, errands | `data/items.json`; captures `data/inbox/` |
| `board` | The week's work, cards that move from Next to Doing to Done | `data/board.json` |
| `journal` | A daily note, saved as it is written | one Markdown file a day in `data/entries/`; captures `data/inbox/` |
| `tracker` | Habits over the last seven days, each with its streak | `data/habits.json`, one file a day in `data/log/`; captures `data/inbox/` |
| `dashboard` | Numbers scripts and agents produce, a card each: steps, a balance, a build count | one file a metric in `data/metrics/` |
| `notebook` | Studies, notes, and reports that keep growing, for a person to read | one file a note or page anywhere in `data/`, named by its day; it shows its brief above its files |
| `room` | A control room: every app's questions on one page, newest first, each opening the app that asks | nothing; it reads the list of what waits once the user gives it to the app |

Every template must pass `artidir check --strict` with no issue at all, follow
the reader's light or dark appearance, give user text its own direction
(`dir="auto"`, CSS logical properties, and `li { text-align: start }` in the
layout, since WebKit's own `match-parent` aligns a list item's Arabic by the
list's direction), keep a log as one file per record,
and, one that saves, save what the user typed and what an earlier save did
not take when the host asks (`artidir.onTeardown`). Its README opens with a heading, `# ` and the template's
word, and then the brief's placeholder; its page's `<title>` and
`<h1 id="title">` hold the same word, and `artidir scaffold` and
`app.create` write the app's name in all three. Its page names
the language of its words (`<html lang="en">`) and keeps hidden what it
hides: `[hidden] { display: none !important; }` comes first in the layout,
which `--style kit` keeps, so no `display` rule shows a hidden element.
The block `<style id="look">` is the template's own look; `artidir scaffold
--style kit` replaces it with the kit's house style, and the layout below it
uses only the properties both define.
