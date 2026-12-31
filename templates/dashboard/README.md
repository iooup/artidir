# Dashboard

What this app is for, in a sentence or two. artidir shows this section as
the app's brief, so whoever makes it writes it here.

## Data

The dashboard only reads: the user's scripts and agents write its numbers,
a card for each file.

| File | Holds |
|---|---|
| `data/metrics/<name>.json` | `{ "version": 1, "label", "value", "unit"?, "at"?, "note"?, "sources"? }`, one metric per file, checked by `schemas/metric.v1.json`; `at` is an RFC 3339 time, when the value was measured, and `sources` lists what it was computed from, each named as text. The cards follow the files' names. |

A file it cannot show — not JSON, too large to read, or without a `label`
or a `value` — is named on the page and logged, so `artidir logs` lists it.

A script writes a metric the way a guest saves, digest-guarded, and names
itself with `--by` — the agent's folder name — so the history shows who
wrote:

```sh
artidir get main:apps/dashboard/data/metrics/steps.json --json   # its revision, if it exists
artidir put main:apps/dashboard/data/metrics/steps.json --base <revision> --by <name> < steps.json
artidir put main:apps/dashboard/data/metrics/steps.json --create --by <name> < steps.json    # the first time
```

## Changing it

Keep this README's first section, the brief, true to what the app is for,
the app in one file, and one metric per file. Run `artidir check --strict`
on this folder, then `artidir open` and `artidir logs` to see it run.
