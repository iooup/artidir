# Manifest examples

Files named `valid-*.json` MUST validate against
[`../schemas/arti.v2.schema.json`](../schemas/arti.v2.schema.json) and load as
valid manifests. Files named `invalid-*.json` MUST fail — either the schema
or the prose rules in [`../format.md`](../format.md) — and be ignored.
`core/manifest` tests load every file here; `script/docs_check.py` checks
they parse as JSON and, when `jsonschema` is installed, that the schema
accepts or rejects them. Run records have examples of their own in
[`runs/`](runs/README.md), and the outbox, receipts, and waiting files in
[`shapes/`](shapes/README.md).

| File | Why it is invalid |
|---|---|
| `invalid-version.json` | `arti` must be 2 |
| `invalid-schemas-not-object.json` | `schemas` maps patterns to schema files |
| `invalid-network-with-scheme.json` | `network` lists host names, without a scheme |
| `invalid-hidden-schema-path.json` | a path may not contain a segment starting with `.` |
| `invalid-pattern-braces.json` | `{` and `}` are reserved in patterns ([`format.md` §6](../format.md#6-patterns)) |
| `invalid-agent-expect-months.json` | an agent's `expect` counts weeks, days, hours, and minutes; a month has no fixed length ([`format.md` §3.1](../format.md#31-agent-cards)) |
| `invalid-folder-name.json` | a folder request's name is a lowercase letter and then lowercase letters, digits, or hyphens ([`format.md` §3.3](../format.md#33-folders)) |
| `invalid-folder-suggest-path.json` | a request suggests a Ref, never a native path; the user chooses the folder |
| `invalid-tile-pointer.json` | a tile's `line` and `count` are JSON Pointers: empty, or beginning with `/` ([`format.md` §3.4](../format.md#34-the-tile)) |
| `invalid-outbox-without-folder.json` | an outbox names its folder ([`format.md` §3.5](../format.md#35-the-outbox-its-receipts-and-what-waits)) |
| `invalid-waiting-file-not-json.json` | the waiting file is a JSON file: its name ends in `.json` |
| `invalid-waiting-answers-unknown.json` | `waiting.answers` is `window` or absent: a value the format does not know would narrow nothing ([`format.md` §3.5](../format.md#35-the-outbox-its-receipts-and-what-waits)) |
| `invalid-inbox-folder-deep.json` | an inbox names one folder directly in `data/`, by one segment ([`format.md` §3.8](../format.md#38-what-an-app-takes)) |
| `invalid-inbox-ext.json` | an inbox takes text files, `txt` or `md`: an extension the format does not know would name files no reader expects |
| `invalid-catalog-waiting-not-object.json` | a list an app asks for in `catalog` is an object, which may say what the app wants it for ([`format.md` §3.6](../format.md#36-lists-a-page-may-be-given)) |
