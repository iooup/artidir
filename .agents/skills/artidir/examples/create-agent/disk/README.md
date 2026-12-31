# Disk

Which folders take the space on this Mac. Measuring them takes minutes, so
the page asks an agent for it: **Measure now** writes one file in the
outbox, and the user goes on with other work.

## Data

| File | Holds | Written by |
|---|---|---|
| `data/sizes.json` | The folders measured last, `{ "version": 1, "at", "folders": [{ "name", "bytes" }] }`, checked by `schemas/sizes.v1.json` | the agent |
| `data/outbox/<id>.json` | One request each, of kind `measure`, with nothing more in it | the page |
| `data/receipts.json` | What became of each request | the agent |
| `data/waiting.json` | An item to see once a measure ended, which artidir shows among what waits for the user | the agent |

The page shows a request as it stands: asked, taken, or how it ended. One
that nothing has taken yet says so, since only an agent that runs takes it.

## Its agent

The skill's `outbox-worker` template, made for this app, with one kind:

```python
"measure": {
    "command": ["python3", "measure.py"],
    "tell": {"done": "The folders are measured", "failed": "The folders could not be measured"},
},
```

`measure.py`, in the agent's folder, measures the folders its own list
names and writes `data/sizes.json` with `artidir put`. The request names no
folder: what is measured is the agent's to say. `tell` is what the user
reads when it ended, in the app's language.

## Changing it

Keep the app in one file, and the schema in step with the data. Run
`artidir check --strict` on this folder, then `artidir open` and `artidir
logs` to see it run.
