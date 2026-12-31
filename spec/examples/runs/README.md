# Run record examples

Run records ([`../../format.md` §3.2](../../format.md#32-run-records)).
Files named `valid-*.json` MUST validate against
[`../../schemas/run.v1.schema.json`](../../schemas/run.v1.schema.json) and
read as valid records. Files named `invalid-*.json` MUST read as records
artidir cannot read, refused either by the schema or by a rule of the prose
that the schema cannot state. The core's tests read every file here as the
core reads a record; `script/docs_check.py` holds each to the schema as the
table says, when `jsonschema` is installed.

| File | Why it is invalid | Refused by |
|---|---|---|
| `invalid-outcome.json` | `outcome` is `ok`, `failed`, or `interrupted` | schema |
| `invalid-time-without-offset.json` | `start` and `end` are RFC 3339 times with an offset | schema |
| `invalid-step-ok-not-boolean.json` | a step's `ok` is `true` or `false` | schema |
| `invalid-end-before-start.json` | `end` is not before `start` | prose |
| `invalid-wrote-not-a-ref.json` | each of `wrote` names a Ref by its grammar, never a path out of its source ([`../../refs-and-storage.md` §2](../../refs-and-storage.md#2-refs)) | prose |
