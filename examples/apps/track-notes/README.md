# Track Notes

A year in notes, month by month. Each month is a section, and each day you
wrote on is a note you edit where it sits; a day may be a span, such as a
week away. A map of the year shows which days have notes, search finds any of
them, and the Review tab holds what your agent wrote after reading the
journal back. A review that comes while the journal is open says so, and
waits until you read it.

The journal here is an example. Remove its days as you go, or ask your agent
to empty it.

## Data

| File | Holds |
|---|---|
| `data/track.json` | The journal, checked by `schemas/track.v1.json`: `{ "version": 1, "order": "asc" \| "desc", "months": [...] }`. A month is `{ id, year, month (1–12), intro, days }`; `intro` is the month's own note. A day is `{ id, day, end, label, text }`: `end` is the last day of a span or `null`, `label` a caption above the note, `text` the note. The app writes it as you type. |
| `data/review.json` | A review of the journal, checked by `schemas/review.v1.json`: `{ "version": 1, title, scope, updated, sections: [{ id, title, blocks }] }`, where a block is `p` (`text`), `quote` (`text`, `cite`), `points` (`items` of `{ label?, text, cite? }`), or `table` (`head`, `rows`). The app only reads it; an agent writes it. |
| `data/tile.json` | What the icon is drawn from, checked by `schemas/tile.v1.json`: `{ "version": 1, "values" }` ([Its icon](#its-icon)). The app writes it after the journal. |

## An agent that writes the review

It reads `data/track.json` and writes `data/review.json`, and nothing else:
the journal is the user's own words. A quote is word for word from the
journal, with its day in `cite`, and a number is one the journal holds or one
counted from it. It writes in the language most of the journal is in, with
`artidir put --by <its name>` and the revision it read, or `--create` the
first time. The journal is private: say what leaves the machine before a
model reads it, and set no schedule without the user's yes.

## Its icon

The icon (`drawing` in `arti.json`) is a year, a mark for each month, with
the day's lines inside it. The marks are the twelve months that end with the
newest one written in, clockwise from the top, from `values` in
`data/tile.json`: how bright a mark is lit is the part of the month's days
that a note covers, as the map of the year counts them. A window that shows
no drawing shows the same as a `curve`.

## Make it yours

The page is one file, and any part of it may change. Hand your coding agent
a request such as:

> Turn my Track Notes app, `apps/track-notes`, into Arabic: every word of its
> page, the names of its months and days, and a page that reads from the
> right. Leave what I wrote in `data/` as it is.

Or ask for less: other colours, weeks in place of months, a mood beside each
day.

An agent that changes it keeps the app in one file and the schemas in step
with the data, and never edits `data/`. Members the app does not know are
kept when it saves. Then it runs `artidir check --strict` on this folder, and
`artidir open` and `artidir logs` to see it run.
