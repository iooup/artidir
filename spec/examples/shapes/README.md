# Shape examples

The outbox file, the receipts file, and the waiting file
([`../../format.md` §3.5](../../format.md#35-the-outbox-its-receipts-and-what-waits)).
The second word of a file's name says which shape it is: `outbox`
([`../../schemas/outbox.v1.schema.json`](../../schemas/outbox.v1.schema.json)),
`receipts`
([`../../schemas/receipts.v1.schema.json`](../../schemas/receipts.v1.schema.json)),
or `waiting`
([`../../schemas/waiting.v1.schema.json`](../../schemas/waiting.v1.schema.json)).
Files named `valid-*.json` MUST validate against their schema and be
written. Files named `invalid-*.json` MUST be refused, either by the schema
or by a rule of the prose that the schema cannot state. The core's tests
judge every file here as the core judges a write, an outbox file whose
`id` has an answer's form as the file that `id` names, since an answer's
file is named by what it answers; `script/docs_check.py` holds each to
its schema as the table says, when `jsonschema` is installed.

| File | Why it is invalid | Refused by |
|---|---|---|
| `invalid-outbox-without-at.json` | an outbox file says when it was asked | schema |
| `invalid-outbox-id-not-its-name.json` | `id` is the file's name without `.json` | prose |
| `invalid-outbox-answer-without-digest.json` | an answer holds the digest the page showed | schema |
| `invalid-outbox-answer-two-answers.json` | an answer holds one of `allow`, `choice`, or `text` | schema |
| `invalid-outbox-answer-id-not-derived.json` | an answer's `id` is the one its `item` and `digest` give | prose |
| `invalid-outbox-answer-name-another-kind.json` | a file named as an answer is one | schema |
| `invalid-receipts-status.json` | `status` is `pending`, `done`, `failed`, `refused`, `expired`, or `unknown` | schema |
| `invalid-receipts-version.json` | `version` is 1 | schema |
| `invalid-waiting-kind.json` | `kind` is `allow`, `choose`, `text`, or `see` | schema |
| `invalid-waiting-choose-without-options.json` | an item to choose from lists its `options` | schema |
| `invalid-waiting-without-digest.json` | an item has a `digest` | schema |
| `invalid-waiting-repeated-id.json` | no two items share an `id` | prose |
| `invalid-waiting-id-with-nul.json` | an item's `id` and `digest` hold no U+0000 | schema |
| `invalid-waiting-option-without-text.json` | an option has a `text` that is not empty | schema |
| `invalid-waiting-repeated-option-id.json` | no two options of an item share an `id` | prose |
