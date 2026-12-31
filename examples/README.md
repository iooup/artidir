# examples

Seed artifacts shipped inside the desktop app and copied into the
workspace additively when its folder is chosen, then topped up each time
the app starts
([`spec/refs-and-storage.md` §7](../spec/refs-and-storage.md#7-seeding)).
Everything here but this `README.md` is the seed, embedded in the core as
it is (`core/src/seed.rs`; a test fails when the two differ). Each file or
folder at the top, and each app in `apps/`, is seeded on its own, only where
nothing has its path; one the user deletes is never seeded again.

They are written for artidir. The templates are not copied here:
`artidir scaffold` and `arti_create_app` make an app from them when an
agent or the user asks
([`templates/`](../templates/README.md)).

| Path | Kind | Routine it serves |
|---|---|---|
| `apps/tasks/` | app | The week's tasks, Next to Done, on a board or in a list, each with a checklist; `data/board.json` with a schema, and a `data/inbox/` a phone can drop lines into. It needs no network, so it is also the view the manual checks open in Claude and the ext-apps basic-host. |
| `apps/budget/` | app | The month's money against a plan: a pace chart, each category against its limit, and every entry; one file per month in `data/months/`, the plan and filing rules in `data/budget.json`, and a bank's CSV export dropped into `data/inbox/` becomes entries, filed by the rules, once each. An agent may suggest a category for an entry To sort in `data/suggestions/`, one file a month; the page shows each with Accept and Dismiss, and only the user files. Its icon is a jar whose coins go out as the plan is spent, from `data/tile.json`, which the page writes. |
| `apps/morning-paper/` | app | A daily paper the user's agent writes before they wake: a lead story and a few short ones, one file per issue in `data/issues/`, on the topics the user sets in `data/settings.json`. A deeper look at a story is asked through the outbox ([`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits)), and the tile says while an issue is unread. The three issues here are invented, and no request waits in the outbox. |
| `apps/before-renewal/` | app | The last day to act before a subscription renews or a warranty ends: the user's agent reads contracts and receipts and writes one file per thing in `data/items/`, with the sentence each date came from; the user confirms or corrects it and says what they decided, in `data/decisions.json`. Its documents are samples in `data/documents/`, and it asks for the folder that holds the user's own. |
| `apps/trade-cards/` | app | A one-person trade journal as a strip of cards, one file per day in `data/days/`: the chart's screenshot from `shots/`, the note, and the prices that give R and the profit or loss. The trades and the charts are invented. |
| `apps/track-notes/` | app | A year in notes: a section for each month, a note for each day written or a span of days, edited where it sits, with a map of the year and a search; one journal in `data/track.json`. An agent may write a review of it in `data/review.json`, which the page only reads. |
| `apps/artivaults/` | app | A folder of Markdown notes read as one place: this workspace's `notes/`, an Obsidian vault, or a folder of several, which the user binds to its request ([`spec/format.md` §3.3](../spec/format.md#33-folders)) and the page never writes. Folders, links and what links back, search, and a note's headings as a map; an agent writes a line for each note, topics, quotes, and screens it designs into `data/agent/` and `data/screens/`. The brief and the screen here are made from `notes/weekend-trip.md` and `notes/welcome.md`, so a change to either is a change to both. |
| `notes/*.md` | files | Markdown with task lists: a first week in the workspace, and a packing list. |
| `artifacts/` | folder | Where the single files an agent makes for the user to keep go, a folder for each project ([decision 36](../docs/decisions.md#36-apps-and-files)). It holds its manifest alone: its name, what it is for, and its order. |
| `AGENTS.md` | file | A short guide for the user's own coding agents: the three rules of an app, `artidir contract`, `artidir check`, `artidir logs`, and `artidir open`, and the card that shows an agent filling an app in the Agents section ([`spec/refs-and-storage.md` §7](../spec/refs-and-storage.md#7-seeding)). |

Each app passes `artidir check --strict` with no issue at all (a core test
holds it), runs on the injected client alone, follows the light or dark
appearance the host states, and gives user text its own direction
(`dir="auto"`, CSS logical properties, and `text-align: start` on list
items, whose own `match-parent` would align Arabic by the list's
direction). Every example carries some Arabic, and the dates in its data
are fixed, never counted from today.
