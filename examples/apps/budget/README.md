# Budget

Where the month's money went, against the plan you set for it: what was
spent and what is left, the pace of spending day by day, each category
against its limit, and every entry, filed by category. Drop your bank's
export into `data/inbox/` and its lines become entries, filed by your rules.

## Data

| File | Holds |
|---|---|
| `data/budget.json` | `{ "version": 1, "currency", "categories": [{ "id", "name", "limit" }], "rules"?: [{ "match", "category" }] }`, checked by `schemas/budget.v1.json`. `limit` is what the category may spend in a month. A rule files an imported line under `category` when its payee contains `match`, ignoring case and accents; the first rule that matches wins. |
| `data/months/YYYY-MM.json` | One month per file: `{ "version": 1, "month", "entries": [{ "id", "date", "payee", "amount", "kind"?, "category"?, "note"?, "source"? }] }`, checked by `schemas/month.v1.json`. `amount` is never below zero; `kind` is `spend` (the default) or `income`. Spending with no `category`, or one the plan does not name, is To sort. `source` is `manual` or `import`. |
| `data/suggestions/YYYY-MM.json` | An agent's suggestions for the month's entries To sort: `{ "version": 1, "month", "by", "at", "suggestions": [{ "for", "category", "match"?, "why"?, "status"? }], "passed"?: ["<id>"] }`, checked by `schemas/suggestions.v1.json`. `for` is an entry's `id`; `category` one the plan names; `match` the payee's words a rule could file it by; `why` the agent's reason; `status` is `dismissed` once the user dismissed it. `passed` names the entries the agent looked at and had nothing to suggest for. |
| `data/tile.json` | What the icon is drawn from: `{ "version": 1, "values" }`, checked by `schemas/tile.v1.json` ([Its icon](#its-icon)). The page writes it when what is left of the plan changes. |
| `data/inbox/*.csv` | A bank export anyone may drop in: a header row with a date, a description, and an amount column (or a debit and a credit column), comma, semicolon, or tab separated. Amounts below zero are spending and above zero income, as most banks export them. Each line becomes an entry in the month of its date; a line already there is skipped, so the same export can be dropped twice. The file is removed once its months are saved. |

The page opens on the latest month that has a file, never on today's, and
dates are calendar days, shown the same in any time zone. Filing an entry
that was To sort offers to add a rule for its payee.

## Suggestions: an agent may suggest, only you file

The page shows each open suggestion under the entry it is for, with
Accept and Dismiss. Accept files the entry as choosing its category does,
saved by the page as your own edit, then offers the rule in the agent's
words; Dismiss marks the suggestion, so it is never made again. An agent
that suggests writes only `data/suggestions/`, never a month: one file a
month, read with `artidir get … --json` and written with `artidir put …
--base <revision>` (or `--create`), keeping every suggestion you
dismissed. On this Mac, the artidir skill's `suggester` template does it
each morning with a coding agent that has no tools at all.

## Its icon

The icon (`drawing` in `arti.json`) is a jar of three coins, a third of the
plan each, under a band that is the plan's limit. The coins go out from the
top as the latest month's money is spent, by `values` in `data/tile.json`:
with `left` the part of the plan not spent yet, the three are `left × 3`,
`left × 3 − 1`, and `left × 3 − 2`, each kept from 0 to 1. A new month, and
a budget with no plan, has its three coins; a month at its limit or over it
has none.

## Adding entries from outside

A script or an agent adds a month's entries the way the page saves,
digest-guarded and checked against the schema, and names itself with
`--by` so the history shows who wrote:

```sh
artidir get main:apps/budget/data/months/2026-10.json --json   # its revision, if it exists
artidir put main:apps/budget/data/months/2026-10.json --base <revision> --by <name> < october.json
```

Write `data/tile.json` after it the same way, so the icon follows at once;
without it, the icon follows when the app is next opened.

## Changing it

Keep the app in one file, keep one month per file, and keep the schemas in
step with the data. Run `artidir check --strict` on this folder, then
`artidir open` and `artidir logs` to see it run.
