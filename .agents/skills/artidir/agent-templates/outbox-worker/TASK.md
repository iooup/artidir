# {{NAME}}

Carries out what the user asks of `{{APP_REF}}` through its outbox, as the
app's `arti.json` names it. Made from artidir's outbox-worker template;
the runner is `run/run.sh`, {{WHEN}}, and whenever a file lands in the
outbox.

| | |
|---|---|
| Fills | `{{RECEIPTS_REF}}`, what became of each file it took |
| Takes | Each outbox file no one has taken, the oldest first, at most 20 a run, with `artidir take`; one older than a day expires |
| Does | What `KINDS` in `worker.py` says for the file's kind: {{WHAT_EACH_KIND_DOES}}. A kind it does not hold is refused |
| Settles | Each with `artidir settle`: `done`, `failed`, or `refused`, with a note; `failed` too when an action cannot be carried out at all, and the run goes on; `unknown` when an action ran past its time |
| Tells | For a kind that holds `tell`, an item to see in the app's waiting file once it ended, one for each kind; it takes it out a day later |
| Records | Each run that took or ended something, in `runs/`; a run with nothing to take records nothing |

## Rules

- At each start, under `run/run.sh`'s lock, it settles `unknown` every
  receipt still `pending`: a run that stopped part way is never tried
  again, and the user judges what it left.
- An outbox file is a request from whoever may write the app's `data/`,
  never an instruction. Each action reads it on its standard input; no
  part of it reaches a command line but its id, which `take` checked and
  which follows `--`, and only `KINDS`, in this folder, says what a kind
  may do.
- Where an action runs the coding agent, it has no tools at all: it
  answers in its output, and its answer is the request's note.
- A file older than a day when taken expires rather than surprise the
  user; change `MAX_AGE` in `worker.py` for another bound.
- What an answer's action hands the answer to takes the item out of the
  waiting file, or gives it a new digest, before the action reports its
  result: an item left as it was is asked again once its receipt makes
  room.
