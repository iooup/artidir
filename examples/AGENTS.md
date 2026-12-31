# Working in this artidir workspace

This folder is an artidir workspace: artidir shows the apps and files in
it, and everything here is an ordinary file that any editor can read and
change.

- An **app** is a folder with an `app.html`; the apps directly inside
  `apps/` are the ones artidir lists in its sidebar. It keeps what it
  remembers in its own `data/` folder, and that data is the user's: when
  you change an app's code, keep its data as it is. Its icon is a picture
  of what the app is for, designed for it: the `drawing` in its
  `arti.json`.
- Documents that keep growing — studies, notes, reports — go in a
  **notebook**: an app made from the `notebook` template, whose
  `README.md` says what goes where in its `data/`.
- A **single file** made to be kept — a page, a picture, a video — goes in
  `artifacts/<project>/`, or in `artifacts/` when it has no project, under
  a new name, never over another file. A page there runs with no network
  and keeps nothing, so it carries all it needs.
- An **agent** that fills an app describes itself in a card in `agents/`,
  `agents/<name>/arti.json`, so the user sees in artidir whether it is on
  time.

## Before you make or change anything

Run `artidir contract`. It prints the rules of an app, the client every app
gets, what fails in the sandbox, and the templates, and names its other
sections. Print those you need: `artidir contract a-notebook` for a
notebook, `artidir contract an-agent-that-fills-an-app` for an agent's
card. It comes with the artidir you run, so it is
current where this file may not be. If your agent has the `artidir`
skill, follow it; in artidir, Settings › Agents › Install Agent Skill…
installs it.

## The loop

```sh
artidir scaffold list apps/groceries --name Groceries  # a new app from a template
artidir check apps/groceries --strict                  # what artidir would refuse or ignore
artidir open apps/groceries                            # open it in the artidir app
artidir logs apps/groceries --since PT5M               # the errors it reported since
```

The templates are `blank`, `list`, `board`, `journal`, `tracker`,
`dashboard`, `notebook`, and `room`; each is a working app with a `README.md` that says what its
data files hold.

## When you write an app's data

Write it with `artidir put`, never straight to disk: it checks the file
against the app's schema and keeps what it replaced in the user's history,
so the user can undo your change. Pass `--base` with the revision
`artidir get <file> --json` gave you, or `--create` for a new file, and
`--by <name>` so the history shows who wrote.

If `artidir` is not on your `PATH`, it ships inside the app at
`artidir.app/Contents/MacOS/artidir`.

This file is a guide for you and the user. artidir itself never reads it as an
instruction; edit or delete it as you like.
