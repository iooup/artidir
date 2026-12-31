# artivaults

Your notes, read as one place: a folder of Markdown files, an Obsidian vault,
or a folder that holds several vaults. It lists their folders, follows
`[[links]]` and shows what links back, searches every note, draws a note's
headings as a mind map, and shows the screens your agent designs from what
you wrote.

It reads the notes and never writes to them. To change a note, press the
pencil in artidir's toolbar: the note's own file opens in the editor.

## The folder it reads

`arti.json` asks for one folder, `obsidian`, and suggests this workspace's
`notes/`. artidir asks you for it when the app opens, and keeps what you
choose; the app's information panel changes it or takes it back, under
Folders. A folder outside the workspace is added to artidir first, with
File › Add Folder….

- Each folder at the top of the chosen one that holds notes is a **vault**,
  with its own screens, folders, and colour.
- With notes beside those folders, or one vault chosen, the app shows it as a
  single vault. New screens and their settings are offered only for a folder
  of vaults.
- Hidden folders, such as `.obsidian/`, are not listed.

## Data

| File | Written by | Holds |
|---|---|---|
| `data/agent/brief.json` | An agent | What it read: a line for each note, the topics they gather under, and passages worth reading again. `schemas/brief.v1.json` |
| `data/agent/tile.json` | An agent | What the app's tile says, and its icon's meters. `schemas/tile.v1.json` |
| `data/screens/<id>.html` | An agent | A screen it designed for one topic ([below](#a-designed-screen)) |
| `data/screens/<id>.md` | An agent; you may edit its text in the app | A page, in Markdown |
| `data/screens/<id>.map.json` | An agent | A mind map: `{ version, title, root }`, a node being `{ text, note?, heading?, collapsed?, children? }`. `schemas/map.v1.json` |
| `data/settings.json` | The app | What you ask of the screens. `schemas/settings.v1.json` |
| `data/boards.json` | The app | How you left each screen: what is folded, wide, or near. `schemas/boards.v1.json` |

The brief and the screen here are examples, made from the two notes a new
workspace begins with. An agent that reads your notes replaces the brief, and
a screen is deleted at the end of its own page.

## An agent that reads the notes

The app runs no agent. Hand yours a request such as:

> Read the notes in `notes/` and fill my artivaults app,
> `apps/artivaults`, as its README says: a line for each note, a few topics,
> and one designed screen for each topic. Change nothing in the notes.

The text of the notes goes to the model that agent uses: it says so first,
and it sets no schedule without your yes. It writes only
`data/agent/` and `data/screens/`, with `artidir put --by <its name>` and the
revision it read, or `--create` the first time, and then runs
`artidir check --strict` on this folder.

### The brief

```json
{
  "version": 1,
  "made_by": "notes-reader",
  "updated": "2026-12-20T09:00:00Z",
  "vaults": ["notes"],
  "notes": [{ "note": "notes/weekend-trip.md", "revision": "sha256:…", "line": "One sentence on what it says." }],
  "topics": [{ "title": "The weekend at the lake", "name": "The lake", "vault": "notes", "line": "What its notes share.", "notes": ["notes/weekend-trip.md"] }],
  "quotes": [{ "text": "A passage, word for word.", "note": "notes/weekend-trip.md" }]
}
```

- A path begins with the vault's name, `<vault>/<folders>/<name>.md`, in the
  brief and in every screen. For a single vault that is the chosen folder's
  own name.
- `revision` is of the bytes the agent read. When the note has changed since,
  the app says so.
- A topic gathers the notes of one vault. `title` is what a screen names it
  by, and stays; `name`, at most 60 characters, is what shows.
- A quote is in its note word for word, so that pressing it finds the place.
- `tile.json` is `{ "version": 1, "line", "values" }`: a short line, such as
  how many notes changed this month, and for each vault, in order, the share
  of its notes that have a line, from 0 to 1.

### A designed screen

One topic, one file. Its head says what it is:

```html
<!doctype html>
<html lang="en" dir="ltr">
<head>
<meta charset="utf-8">
<title>The weekend at the lake</title>
<meta name="description" content="One sentence, for its card.">
<meta name="topic" content="The weekend at the lake">
<meta name="vault" content="notes">
<meta name="made_by" content="notes-reader">
<meta name="updated" content="2026-12-20T09:00:00Z">
<meta name="made_from" content="notes/weekend-trip.md sha256:…">
</head>
<body>
<article class="t-teal">
  <header class="open"><h2>A question or a claim</h2><p>How to read what follows.</p></header>
  <ol class="flow"><li data-note="notes/weekend-trip.md">Leave after lunch</li></ol>
</article>
</body>
</html>
```

- `lang` and `dir` are those of its words. The forms are drawn from the side
  `dir` names.
- `made_from` is one `meta` for each note it was made from.
- `data-note` on any element shows that note beside the screen when it is
  pressed, at `data-heading` when it has one.
- Each part of the `article` becomes a panel, named by its own heading or its
  form. The app adds the notes' open tasks, their quotes, and their list, as
  they are now, so a screen repeats none of them.
- It is shown, never run: ordinary text elements and inline SVG are drawn, and
  its own `<style>` applies to it alone. Scripts, links, images, forms,
  frames, and whatever loads a file are left out. At most 256 K characters.
- A topic asked for in `data/settings.json` (an entry with `created`) is
  designed under that entry's own file name, from the notes in its `from`, to
  answer its `question` and `ask`. The agent reads the settings and never
  writes them.

The kit is drawn in the app's own type and colours, light and dark. A colour
is one of `t-indigo t-violet t-sky t-teal t-green t-amber t-rose t-slate`. Its
parts are `hero` (`kicker`, `thesis`, `lede`), `grid` and `cols` of `card`,
`stats` of `stat` (`n`, `label`), `timeline` (`when`), `steps`, `pull`,
`callout`, `pros` and `cons`, `tags` of `tag`, and `wayout`, one or two
`section`s that end it.

A form is a class on plain HTML. The agent gives the structure, and the app
measures and draws:

| Form | Markup | Drawn as |
|---|---|---|
| `metro` | An `ol` of 2 to 5 lines, each a `strong`, a `p`, and an `ol` of stations | Lines that meet where a station has the same words |
| `score` | A `ul` of cases, each a `strong` and an `ol` of what it calls for | What the cases share, in order |
| `life` | A `div` with `.high`, `.low`, and an `ol` of 3 to 7 items `up`, `mid`, or `down`, each with a `.when` | An idea through time, as wide as its notes are many |
| `balance` | A `div` of two `.side`s, each an `h3` and a list, and a `.missing` | Two pans, leaning to the side more notes support |
| `chain` | An `ol` of 3 to 6 steps, the last `end` | Links; one that names no note is broken |
| `changed` | An `ol`, each item a `del`, an `ins`, and a `p` | What changed between two passages |
| `recall` | A `div` of `blockquote`s with `mark`s | Passages with their marked words covered until pressed |
| `mindmap` | A `ul` with one item, the root, and lists under it | A mind map |
| `network` | A `ul` of items, each with an `id` and `data-links="<id> <id>"` | Nodes and their ties |
| `orbit` | A `div` with a `.core` and a list of at most 10 | A core and what stands around it |

By their rules alone: `quotes`, `matrix` (four `.q`, with `.x` and `.y`),
`versus` (`.side`, `.vs`, `.side`), `layers`, `flow`, `river` (items with a
`.when`), `cloud` (`w1` to `w5`), `questions`, `glossary` (a `dl`), and
`compare` (a `table`).

## Its icon

The icon (`drawing` in `arti.json`) is the door of a vault. No part of it is
lit from the data. A window that shows no drawing shows `meters`, a track for
each vault, from `values` in `data/agent/tile.json`.

## Make it yours

The page is one file, and any part of it may change. Hand your coding agent a
request such as:

> Turn my artivaults app, `apps/artivaults`, into Arabic: every word of its
> page, its dates and counts, and a page that reads from the right. Leave my
> notes and what is in `data/` as they are.

Or ask for less: other colours, larger text, a list of the notes by tag.

An agent that changes it keeps the app in one file, draws a note, a screen,
and the brief as elements and never as markup, and keeps the schemas in step
with the data. Then it runs `artidir check --strict` on this folder, and
`artidir open` and `artidir logs` to see it run.
