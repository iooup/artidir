# docs/site

The pages of <https://artidir.com>: the first page, the downloads, the Mac app,
the iPhone app, Linux, safety, the gallery with a page for each app in it, and
the guide. Every page is in English and in Arabic, and the site opens in
English. The link `EN / AR` in the bar leads from a page to the same page in
the other language.
[The agent guide](../agent-guide.md#read-more) links each one. The pages
restate the contracts and own none.

The bar at the top of every page links pages, never a part of its own page: the
Mac app, the iPhone app, Linux, the gallery, and the guide; an icon beside the
language leads to the public repository. The foot of every page links those,
safety, the public repository, and the maintainer on X. The button in the bar
leads to `download.html`, which holds what to get for a Mac, an iPhone, and a
Linux server, the reader's own device first; the steps stay on each one's page.
There, on the Mac app's page, on the first page's first screen, and in
`docs.html`, a button downloads the Mac app, and says beside it which macOS and
which Macs it runs on
([`docs/releases.md`](../releases.md#what-a-release-needs)). On a phone, which
cannot open that file, the first screen's button leads to `download.html`.

Every button (`.btn`) is round. One that downloads a file has an arrow, which
`site.css` draws by where the button leads, and no other button has it.

The pages name artidir's own terms, show the thing at work, and make no
promise about it: no slogan, no count of apps, and no badge of a store. One
thing they show is not built: the app for the Linux desktop in `linux.html`,
which says inside the drawing itself that it comes later, and gives no date
([`ROADMAP.md`](../../ROADMAP.md#next)).

`script/site.py` builds the public copy, into `target/site` by default, and
its opening comment says how that copy differs from the pages here.
`script/docs_check.py` holds the pages to their links, their translations,
the limits they show, and the `artidir contract | head` samples.

## What a page is made of

| File in `assets/` | What it holds |
|---|---|
| `site.css` | The frame every page has: its colors, its bar, its parts, and the list beside them |
| `figures.css`, `figures.js` | The figures, each named by `data-fig`, and what they share: a revision, and copying |
| `device.css`, `mac.js`, `phone.js`, `ground.js` | The Mac window and the iPhone app at work, and the ground of the window's Home |
| `cards.css`, `cards.js` | The first page: its cards, how its first screen opens, and the grounds and the close-ups in them |
| `space.js` | The host in memory that runs an app on a page |
| `workspace.js` | What every drawn screen shows: one workspace, the same on each page |
| `download.css`, `download.js` | The downloads, and which of them is for the device that reads the page |
| `gallery.css`, `gallery.js` | The gallery |
| `app.css`, `app.js` | An app's own page |
| `vaults.css`, `vaults.js` | What artivaults' page adds to that: the app over three folders of notes, the editor beside an agent, and three small apps over a folder each |
| `guide.css`, `guide.js` | The guide's text: steps, code, tables, sentences to copy, and the way to the page before and the page after, which follows the list at the side |

A page loads only what it uses. `prices/` is a small app of the site's own,
which the figures open and change. `vaults/` holds what artivaults' page
shows ([below](#the-notes-on-artivaults-page)).

The pages and the scripts here are written in Arabic. The English of a page
is in `<name>.en.json`, and the English of what more than one page or a script
says is in `common.en.json`. A page is served in English at its own address,
`/mac`, and in Arabic beside it, `/mac-ar`; the first page's Arabic is at
`/ar`. The build fails on a page with no table, on a run of words with no
English, and on English that nothing uses.

## The apps in the gallery

`gallery.html` shows every app of [`examples/`](../../examples/README.md),
and requests to copy
([decision 60](../decisions.md#60-the-apps-on-the-site)). Its card opens the
app's own page, `<name>.html`, where the app is at work beside its files.
That page runs it from what the build writes of `examples/apps/<name>`:
`apps/<name>.json`, the app as a guest with its sample, and
`apps/<name>.zip`, its folder. No page holds a copy of an app, so a page
opened from this folder starts none. To see one run, build the site and
serve it:

```sh
python3 script/site.py
python3 -m http.server --directory target/site 8080
```

The first page opens Track Notes on days of its own, dated from the day the
page is opened, and `figures.js` writes them, with the review an agent makes
of them.

Two apps are in Arabic on the Arabic pages: Track Notes, by
`track-notes.ar.json`, and artivaults, by `artivaults.ar.json`. Each table
holds the runs of the words of the app's page beside their Arabic, and how
many times the page has one where that is not once, with what a page read
from the right needs of its script and its styles. The build fails when a
table and its app differ, so a change to the app's words is made in the
table too. They are in Arabic on their own pages and inside the drawn Mac
and phone, where Track Notes has the sample `track-notes.sample.ar.json`,
but for the first page's days, and artivaults has the one it ships, over the
workspace's notes. The other apps are in English on both, as they ship.

`space.js` is a host in memory. It checks the revision of a save, and that
it is in `data/`; it checks no schema, and what it keeps is gone when the
page closes. It lists only the features it has, so an app asks it for no
other.

## The notes on artivaults' page

`vaults/` holds samples written for that page, in both languages, and three
small apps of the site's own, which are in no gallery:

| In `vaults/` | What it holds |
|---|---|
| `ar/notes/`, `en/notes/` | The folders of notes. A note's file on the page is named by its first heading |
| `ar/screens/`, `en/screens/` | The screens an agent made in artivaults of three of the folders, and the one the button there writes, in `later/` |
| `apps/` | The three small apps, in Arabic. `en/apps/` has the English of each one's words |
| `ar/days/`, `en/days/` | What an agent writes for the three apps each day, and what changes in their notes |
| `ar/folders.json`, `en/folders.json` | The folders' names |
| `ar/duet.json`, `en/duet.json` | The note the editor and the agent beside it change, and the words each looks for or adds |
| `first.json` | The screen each of the three folders opens on |
| `diary.json`, `ages.json` | The numbers of the diary's days, which the build writes out as notes in each language, and how old each other note is |

A study, a medical limit, and the times of the eclipse each have their
source in the note that gives them. The numbers the three apps show are worked
out by the apps from the notes, so a change in a note changes the page.
The build writes it all into `apps/vaults.json` and `apps/vaults-en.json`,
and fails when a screen, a day, or a link names a note that is not there, or
when `first.json` names a screen that is not.

## The mark

The mark is a snail that is a folder: the tab is its head, and a whorl of
one turn is cut into its body, white on indigo. The folder says `dir`, as
the name does ([decision 35](../decisions.md#35-the-name)), and it reads at
16 pixels. A folder as the snail's shell is refused: two objects that
compete when small. So are gloss, clay, and more turns, which lose the
shape when small.

## Copies that nothing checks

The pages hold pictures, outputs, and drawings of things that live
elsewhere. When one of these changes, make its copies again:

| When this changes | Make again |
|---|---|
| The first page's first screen | `assets/share.jpg`, its picture in Arabic, and `assets/share-en.jpg`, in English: once Track Notes is open on both screens, the window 1500 by 788, kept at 1200 by 630 |
| The words or the shape of what `doctor`, `check`, `scaffold`, `get`, or `put` prints | The outputs in `tools.html`, `schedule.html`, and `write-app.html`: copies of real runs, so run them again. And the figures that show `scaffold`, `check`, and `put` on the first page, in `figures.js` |
| The icon of an app in `examples/apps/`: its `icon`, `accent`, `drawing`, or the values it shows | Its drawing in `workspace.js`, in the gallery, on the first page, and on its page and those of its neighbors |
| The look of an app in `examples/apps/` | Its picture in the gallery, `assets/apps/<name>.webp`: its own run on its page, dark, 900 by 616, kept at 1520 by 1040. Trade Cards is at its September tab, and artivaults is over the folder `sleep`. For artivaults and Track Notes, `<name>-ar.webp` too, of the run in Arabic. For Morning Paper, `assets/apps/morning-paper-phone.webp` too: the same run, 390 by 740, kept at 780 by 1480 |
| What an app in `examples/apps/` does, its sample, its files, or who writes one (its README's table) | Its words in `gallery.html`, on the first page, and on its page, with what the button there writes as an agent, which follows the sample. For Morning Paper, that is `issue` in `workspace.js`, which the first page writes too. For Track Notes, the days and the review of the first page as well, in `figures.js` |
| A note, a screen, or a day of one language in `vaults/` | The same in the other language, with the same numbers |
| The shape of artivaults' data, or how its screens look | `brief.json` and the screens in `vaults/`, in both languages |
| The Mac app's text editor: Read and Edit, or what it says and offers when a file changes on disk | The editor beside the agent on artivaults' page, in `vaults.js` |
| What artivaults or the window does with a folder of notes: links, search, editing, or history | The table for those who know Obsidian, in `artivaults.html` |
| The eclipse of 2 August 2027, once it is past | The Study sample on artivaults' page, which looks ahead to it |
| Words added to the page of Track Notes or artivaults | `track-notes.ar.json` or `artivaults.ar.json`: the build finds a run of words that is gone, and none that is new |
| The sample of Track Notes | `track-notes.sample.ar.json`, its days, all but 15 August and 15 September, and its review, in Arabic |
| The agents, their schedules, or the questions in the samples of `examples/apps/` | `agents` and `questions` in `workspace.js` |
| The desktop host's side of the bridge: the handshake, `InitialState`, a tool's name or answer ([`spec/bridge.md`](../../spec/bridge.md)) | `space.js`, which answers an app as that host does. Run every app on its page |
| The apps in `examples/apps/`: one more, or one less | The gallery, its icon and its line on the first page, a page of its own, and its drawing in `workspace.js` |
| How a chat service, or a site that builds apps, keeps a page an agent made, and its data | The table `page` in `compare.html`. It names no service |
| A template | Its row in `write-app.html`. The size of a template's page and the number of a template's files in `compare.html`, and in `docs/compare.svg`, which the repository's README shows, each from the smallest of `templates/` to the largest: measure them |
| The four sentences at the foot of the first page | The same four in `idea.html` |
| The first three rules of `artidir contract` | The same three at the top of `write-app.html` |
| A page of the guide: one more, another name, or another place | The list at the side of every page of the guide, whose order is the order to read them in |
| A part of a page of the guide: one more, or another heading | The list of that page's own parts, in the page |
| What `artidir-run`, `artidir-keys`, or `artidir-query` does, or prints | Their cards in `safety.html`; for the first two, their tables in `tools.html`, and the steps and the output in `schedule.html` |
| A function of `window.artidir`, or a field of `arti.json` ([`spec/bridge.md`](../../spec/bridge.md), [`spec/format.md`](../../spec/format.md)) | Its row in `client.html`; for a field of an agent's card, the table in `schedule.html` too |
| A command, an MCP tool, or a grant | The tables of `tools.html` and `mcp.html`, the switches in `agents.html`, and who may do what in `safety.html` and `permissions.html` |
| The checks of a save, their order, or its steps ([`spec/refs-and-storage.md`](../../spec/refs-and-storage.md)) | The seven steps in `safety.html`, with their figure in `figures.js` |
| What the history keeps, or the size of a file that may be read or written ([`spec/limits.md`](../../spec/limits.md)) | Their words on the first page, and in `mac.html`, `fix.html`, and `mac.js`; the size of a write, in the second step of `safety.html` |
| A time measured of the core or of the Mac app | The times in `mac.html`, and beside the comparison on the first page |
| The policy of an app's page ([`spec/rendering.md`](../../spec/rendering.md)) | The frame that tries to leave in `figures.js`, for `safety.html` |
| An agent template of the skill, or one of its tasks | The templates in `schedule.html`, and the tasks in `agent-skill.html`, each with a request that starts it |
| Where the skill is installed, or what `doctor` says of it | `agent-skill.html`, and the outputs of `doctor` in it and in `tools.html` |
| What the skill does with a request, where it writes, or the switch a chat agent needs for it | Every request in `ask.html`. The gallery shows four of them, in both languages, and links to the rest |
| The Mac app's window: its sidebar, Home, Agents, Waiting, History, the inspector, the search, or what it asks before an app uses the network, a folder, a database, or a key | `mac.js`, `device.css`, and `figures.js`, in the app's own words; the states of an agent in `agents.html`; the question and the buttons in `permissions.html`; the drawing of the window's parts, the five parts of Settings, the menus, and the keys in `usage.html`, and the steps in `docs.html` and `fix.html`; then both share pictures |
| The Mac app's Devices pane, or how a phone reaches the Mac | The steps in `connect-phone.html` and the drawing of the pane beside them, what a phone needs and its switches in `iphone.html`, and what a phone may do when it is added in `permissions.html`, in the app's own words |
| The phone app's screens, its buttons that pair a Mac, or what it says when the Mac does not answer | `phone.js`, which `connect-phone.html` shows too, the buttons and the table of what does not connect in `connect-phone.html`, and what `iphone.html` says of a Mac asleep. Once it is tried on an iPad or with a synced folder, the words in `connect-phone.html` that say it is not. Once it leaves TestFlight, needs a newer iOS, or the link there changes, the button, the steps, and the question in `iphone.html`, its card in `download.html`, the words of every page that names TestFlight, and those in [`agent-guide.md`](../agent-guide.md#not-there-yet). For its screens, both share pictures too |
| `artidir device`, `artidir serve`, `script/install.sh`, or how a phone reaches a server | The steps in `server.html`, the commands and the words in `linux.html`, and the command in `download.html`. Once the Mac app opens a server with no window, the words there that say it does not, and those in [`agent-guide.md`](../agent-guide.md#not-there-yet) and [`server.md`](../server.md) |
| The kinds of file that open with no app ([`spec/rendering.md`](../../spec/rendering.md#6-built-in-viewers)), or what a device may change of them; how the apps show a file, name its kind, and draw its icon | The two choices on the first page with the folders under one of them, `KINDS`, `SHEETS`, and `fileView` in the scripts, «تطبيق أو ملف» in `iphone.html`, and the switches in `connect-phone.html` |
| The macOS or the Macs the Mac app needs, where it is downloaded, or its cask's name, the language of its interface or of the phone app's, or when it looks for a newer version | Their words in `mac.html`, in `download.html`, on the first page, and in `docs.html`; the phone app's language in `iphone.html` |
| The mark | `assets/mark.svg`, `assets/snail.svg`, and `MARK_COLORS` in `script/site.py`; then both share pictures. The Mac app draws the same mark in its own repository |
