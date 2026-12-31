# The window

What each surface of the desktop window shows, for whoever builds one. A
window's own repository sizes and draws these surfaces. What it sends and
reads is in [`spec/`](../spec/README.md), which wins where the two differ;
the reasons are in [`decisions.md`](decisions.md#28-the-window). A phone's
app decides for itself where it shows an app's agents and what waits.

The window has three nouns: apps, folders, and agents. What has a face is an
app; everything else is a file in a folder.

## Everywhere

- **A Mac window first.** Its parts are the system's; glass goes on
  controls, never on content.
- **The shell draws no web content of its own.** Its only web views are
  guest containers and the script-free ones that show a file
  ([`rendering.md`](../spec/rendering.md)).
- **Every shortcut is a menu item.**
  [`rendering.md` §1](../spec/rendering.md#1-guest-container) says which
  keys reach a running app first.
- **The accent marks state**: the selection, what is new, a button while
  what it opens shows. A dot in the text's color marks what is open, and a
  soft fill what shows in the sidebar and in the Agents list.
- **One icon for each kind of thing**, app, folder, and file, in every
  theme. The Artifacts folder alone has one of its own.
- **A file is named as it reads**: without its extension, a day its name
  begins with set apart. The tooltip and VoiceOver keep the whole name, and
  `arti.json` keeps it everywhere.
- **One name for each thing.** A button that does what a menu item does
  takes its title.
- **Workspace text is shown as text**, in its own direction: from the right
  when its first letter is Arabic or Hebrew. The interface is English, left
  to right.
- **Color is never the only sign.** A state is a colored dot beside words in
  the text's color.

## The toolbar

- It heads what shows: the title, then where it is, on one line, the folders
  above it in the title's menu.
- A page that sets its title in its content has none on the toolbar.
- The sidebar button, the mark, which leads Home, Search (⌘K), and Recents
  stay while the sidebar hides. The mark stands without its square, in the
  text's color.

## The sidebar

It holds Apps, then Folders. Its foot, which stays in view, holds Waiting,
while something waits, and Agents, over Settings, Devices, and the Overview,
from the left. No critical action stands there but an update's. While apps
run with a channel open, on the user's word
([`rendering.md` §2.1](../spec/rendering.md#21-channels-csp-does-not-close)),
a line over the foot says so, and opens Settings › General, which takes the
word back. While an update of the Mac app waits for the user's click, a
capsule over the foot names its version and offers it
([`cli.md` §4](../spec/cli.md#4-distribution)). Installing it quits artidir,
once the dirty-state guard
([`ARCHITECTURE.md` §11](../ARCHITECTURE.md#11-failure-model)) lets it.
Close hides the capsule until artidir quits. Where the core cannot run there
is no sidebar, and the capsule stands under the words that say so.

- **Apps** is the rail: `main:apps` and the apps the user pinned, as tiles,
  four a row and three rows at most. Home shows the rest.
- **A tile** is the app's icon and its name on one line, with the line and
  count its `tile` gives
  ([`format.md` §3.4](../spec/format.md#34-the-tile)). The window adds no
  mark of its own for an item that waits.
- **Marks sit on the icon**: a dot under an open app, one in the accent for
  something new, one for the state of an agent that needs the user, and
  Close, at the top left, under the pointer.
- **Something new** is a file the app's agents fill, written by another than
  the user after the user last saw the app, while no window shows it. A
  write that history gives to the shell or the app is the user's own. An app
  never seen holds nothing new. `state.json` keeps `seen`
  ([`refs-and-storage.md` §6](../spec/refs-and-storage.md#6-preferences-and-machine-state)).
- **Open apps** stand in up to two rows of their own under the grid, in the
  order they opened, in the rail or not. An app leaves its place as it opens
  and returns as it closes, so it never shows twice; a group keeps its
  place. No tile moves from under the pointer, where a second click would
  land on its neighbor.
- **Folders** starts with Artifacts, while the workspace holds that folder,
  then the workspace, then the mounted folders, each with its open files
  under it; an open file of Artifacts stands under Artifacts. The folder
  the window is in shows as open.
- **Agents** is one line: how they stand, with a dot while one needs the
  user. **Waiting** shows only while an item waits for an answer or an
  agent proposes a change, and says only how many of each.

## Arranging apps

- The order is the user's, kept as `layout` in `state.json`; nothing on disk
  moves. An app it does not place comes last. ⌘1–9 follow it, whatever is
  open.
- A group only arranges the rail. It holds apps, never groups, wears their
  icons, never a folder's, and carries their marks, so a closed group hides
  none. It opens over what shows, its name a field. No two share a name; an
  empty one goes.
- An app dropped on another makes a group; on a group, it joins; beside a
  tile, it goes there; past the last, to the end, out of any group. The
  menus and VoiceOver do it too.
- A grid takes only the rail's own kind of drag: text from elsewhere moves
  no tile, and a tile dropped on a document writes nothing.

## The first launch

- Until a workspace folder is chosen
  ([`refs-and-storage.md` §1](../spec/refs-and-storage.md#1-sources)), the main
  window shows one question in place of the sidebar, the content, and the
  toolbar: the mark, what artidir is in one line, and Get Started, which
  Return presses. On a Mac where no folder was ever chosen the window never
  opens on an empty sidebar.
- One line under the button says where the apps will live and that a few
  examples come with them, beside the quiet link Use a Different Folder….
  The picker it opens says what artidir puts in that folder, and that it
  never replaces what is there. No folder is made before one of the two is
  chosen, and the menus' commands that need a workspace rest until then.
- Then Home, with its apps, and the sidebar take the question's place: at
  once with Reduce Motion on.
- What failed is said under the line, and the question stands.

## Home

- It shows every app and group of the rail in the rail's order, and a drag
  arranges them there too. The folders stand there only while the sidebar is
  hidden.
- Under an app's name is its tile's line, or else how long ago its agents
  last wrote there.
- The toolbar says how many apps hold something new. A click dims the rest
  and moves and hides nothing. A field narrows the apps by their own name
  or their group's, and takes the keyboard only when clicked.
- A dock at the foot holds Search, Waiting as the sidebar shows it, and the
  apps and files open. It is Home's alone: nothing is drawn over an app's
  content.
- The ground is the `ground` preference. It is drawn natively, faint enough
  that every name reads over it, and neither the pointer nor an assistive
  app meets it.
- A report that asks nothing lands in its app and has no place on Home.
- **While no agent on this Mac was given the skill**, a card over the dock
  offers to set one up. Set Up… shows each link it would make, for the skill
  and the command together, and Install makes them
  ([`cli.md` §4](../spec/cli.md#4-distribution)). The card then gives a first
  request to copy, until Done. No Thanks ends the offer for good; Settings
  still installs both. The card never shows before the workspace is chosen,
  nor in a window that shows another machine.

## The library

- It shows one folder at a time, under its name, its `desc`, and the way
  back up: its folders, then its apps and files, with tabs by kind. Reads
  stay bounded: a page at a time, a folder counted only once it opens, only
  what is on screen watched.
- The order is the manifest's `sort`, else the latest first; a day a name
  begins with counts as a time. Sort By changes it until artidir quits and
  writes nothing.
- **Customize…** sets the `name`, `desc`, `icon`, and `sort` of a folder
  below a source's top, with `file.write` at the revision it read, or
  `file.create`. It keeps every member it does not set, in order, and
  refuses a manifest it cannot read. It never customizes an app, whose agent
  changes its manifest.
- **Show Data Folder**, among an app's actions, shows the app's `data/`. The
  library never shows the app's top: its entry, manifest, and schemas are
  its agent's to change.

## The Artifacts folder

`main:artifacts` holds single files made to be kept, each whole by itself:
a page, a picture, a drawing, a video, a document. A folder directly in it
is a project, and a file directly in it belongs to none. It is an ordinary
folder, seeded with a manifest that names it
([decision 36](decisions.md#36-apps-and-files)); the window knows it by its
place and draws it as the library with these differences.

- **It shows its own files and its projects' together**, and the tabs by
  kind count and narrow them all. Search finds them as it finds any file.
- **Group By** puts them under their project, the one written last first
  and No Project last; under the time they were last changed; or under
  their kind. It lasts until artidir quits and writes nothing, as Sort By
  does. A project's heading opens its folder, which shows as any other.
- **A tile names its project** while the grouping does not.
- **Reads stay bounded**: each project gives its first page, and one that
  holds more says so and opens. A folder inside a project shows when the
  project opens. While the folder shows, each project's folder is watched,
  on screen or not, so what is saved there shows.
- **A project with no file to show** keeps its heading under All, whatever
  the grouping, and says why: empty, unreadable, or folders alone.
- Its `arti.json` is no artifact and is not shown.

## The inspector

For an app it shows the manifest's description and the app's brief, the
first section of its `README.md`, as bounded plain text, never an
instruction. For an agent it shows what
[the Agents section](#the-agents-section) says. Settings, Waiting, and the
Overview have none.

## Making and opening

- **The window makes no app but from a lone page.** The user's agents make
  and copy the rest. Make It an App…, offered for a standalone page alone,
  asks for a name and sends `app.create { from }`
  ([`api.md` §3](../spec/api.md#3-methods)). It first shows what `check`
  names in the new app, a script's address as text that opens nothing.
- **New File** (⌘N) asks for a name and calls `file.create` with no content
  in the folder shown, the one that holds the file shown, or the workspace's
  top. The file opens in Edit. New Window is ⇧⌘N.
- **A file's name is chosen once.** Untitled moves on to Untitled 2 when
  taken; a name the user typed is never changed, and one that exists
  replaces nothing. A name with no text kind becomes Markdown; a page, an
  image, a PDF, and `arti.json` are refused.
- **It makes no file in an app's folder**, `data/` included.
- **An artifact in a window of its own shows there alone.** Opening it
  again, from anywhere, brings that window forward and opens no tab: a
  second would run the app twice on one `data/`.

## Pages

Settings, the Agents section, Waiting, and the Overview are pages over the
tab shown, until the window shows anything else. Each opens from the menus
too. Only Settings (⌘,) has a shortcut, so no key is kept from an app. The
tab under a page counts as shown, and its app as seen.

Settings › Devices offers a new device everything, chosen, and asks before
it makes a new code, since the device must then pair again. While a device
may reach this Mac, closing the last window leaves artidir open until the
user quits it.

The foot's Devices is a button that names the machine the window shows, with
a dot for whether its core answers. It opens a list over the foot, never
wider than the sidebar: that machine, the user's other machines, each a click
to show in its place, and Add Mac…; then, while the window shows this one,
whether devices may reach it, and each device with what it holds. The rest,
with a pairing code, which shows once, is in Settings › Devices, which also
removes another machine.

A window that shows another machine
([`api.md` §1.1](../spec/api.md#11-a-core-on-another-machine))
names it in its title and over the sidebar, or over the content while the
sidebar hides, and offers nothing that acts on this one. Switching runs the
dirty-state guard, then starts at that machine's Home. While it connects, or
when it cannot, the window says so, and why, with the way back to this
machine. A connection lost later leaves the window as it is under a line that
says so, with a button to connect again.

The Overview shows the apps and files open in the window, in the order they
opened, each a picture to show or close. A running app's is a still
([`rendering.md` §7](../spec/rendering.md#7-previews-and-thumbnails)), and
none starts a guest. Close runs the dirty-state guard first.

## The Agents section

It and an app's control read `catalog.agents` alone
([`api.md` §3](../spec/api.md#3-methods)), and grant, run, schedule, and
write nothing.

- **On an app**, the toolbar shows an agent that fills it, one that needs
  the user first, with its state's dot and how long ago its agents last
  wrote there, the user's own writes not counted. An app no agent fills
  shows nothing, nor does an app opened as it was. A click tells each
  agent's state, why it needs the user, its last write there, when it is
  next due, its newest run, and what runs it and where.
- **The list** has one line for each agent, in four groups, each shown only
  while it holds one. **Needs You** leads: late, invalid data, or a failed
  run, each with why and Copy Prompt. **Fills Nothing Here Now** holds an
  agent whose every fill is `absent`; **On a Schedule**, one with an
  expectation; **On Request**, the rest. The apps no agent fills follow.
- **The inspector** adds how near an agent is to late, by its fill furthest
  through its expectation, and names two stops: its task, through a prompt,
  and its access, in Settings › Agents.
- **A failed run says why** in the newest valid run's `note`, shown as data;
  the window never guesses from other text. When an agent wrote past its
  newest run record by more than its tightest expectation, the window says
  how long its runs went unrecorded. The times are the core's, never the
  window's clock.
- **Copy Prompt** opens the prompt artidir wrote from what the core
  computed, whole and editable, with no text of a card or a run in it.
- **The Dock icon** counts, while artidir runs, the agents in Needs You and
  the items that wait for an answer.

## What waits for the user

- **One list for every app**, from `catalog.waiting`
  ([`api.md` §3](../spec/api.md#3-methods)): items that take an answer and
  have none, then those answered, then those only to see, each group newest
  first by `since`. A row names the app, which a click opens, and shows the
  item's `title`, `detail`, and how long it has waited, each as text.
- **The user answers in the row**, and the window sends `waiting.answer`
  with the digest it showed. When the core refuses because the item changed
  or was answered elsewhere, the row shows the item as it is now. A row
  whose app names no outbox only opens the app.
- **An answered row says** who answered and what became of it, and leaves
  when its item leaves the waiting file.
- **The window prunes settled answers** with `waiting.prune`, where it
  `mayAnswer`: as it starts reading the list, when the app's receipts
  change, and when a list shows a settled answer. It shows nothing of it.
- **What is missing is said**: an app's file the core could not read, or a
  list it cut.
- **What agents propose stands on the same page**
  ([`refs-and-storage.md` §10](../spec/refs-and-storage.md#10-proposals)).
- **The count** is of items that take an answer and have none, from that one
  call: the window walks no app's `data/`.
- **Only the page answers.** The sidebar's card, Home's dock, and the Dock
  icon lead to it, so the user reads the item first.
- **A notice, in artidir's name alone.** The user turns notices on in
  Settings, and artidir asks macOS for leave only then. While it runs and is
  not the app in front, it posts one for an item that comes to
  `catalog.waiting`, one to answer or one to see, and one for an agent that
  comes to need the user. It names the app or the agent and gives the item's
  title or the agent's state, each as text on one line. What comes within ten
  seconds is one notice with a count.
- **A click opens the item** on this page, or the agent in the Agents
  section. A notice goes when its item is answered or leaves the list. What
  was there when artidir started posts none: the Dock icon counts it.
- **No page posts a notice,** or learns whether one was shown. A notice for
  an item comes whoever wrote it in the app's waiting file, a running page of
  the app too, and gives its title under the app's name. No menu bar item
  tells of what waits, and an item that comes while artidir is closed waits
  to be seen. An app's own reminders are an `.ics` file in its `data/`.

## The document's page

Read and Edit are one page with one toggle, ⌘E; Use Selection for Find takes
⌥⌘E. [`rendering.md` §6](../spec/rendering.md#6-built-in-viewers) and
[§8](../spec/rendering.md#8-markdown-safety) hold the rest.

## An app's icon

- It is the app's drawing, else its tile's shape, else its glyph
  ([`format.md` §3.10](../spec/format.md#310-the-drawing)), lit in the
  accent on a plate of glass, dark in the dark and clear in the light.
- It reads on its plate at 3:1, and at 4.5:1 with Increase Contrast. With
  that or Reduce Transparency the plate is opaque and nothing glows.
- It goes out while an agent that fills the app needs the user: the glass
  loses its color and the drawing stays. The window decides this from the
  agent's state, never from the app's file: an agent that stopped writes
  nothing.
- The light is never the only sign: the dot, the line, the count, and
  VoiceOver say it too.
