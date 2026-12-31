# Specification

These files are normative. The key words MUST, MUST NOT, SHOULD, SHOULD NOT,
and MAY are used as in RFC 2119. Each file owns one contract; others link to
it rather than restating it.

| File | Owns |
|---|---|
| [`format.md`](format.md) | Artifact kinds, what an app may do, the optional `arti.json`, network requests, paths, patterns, validation |
| [`refs-and-storage.md`](refs-and-storage.md) | Sources, Refs, secure resolution, reads, revisions, writes, preferences, machine state |
| [`capabilities.md`](capabilities.md) | Principals, capabilities, grants, operations, minting and revocation |
| [`api.md`](api.md) | Core JSON-RPC API: methods, notifications, errors, versioning |
| [`bridge.md`](bridge.md) | Bridge v2: the guest ↔ host protocol in the MCP Apps dialect |
| [`rendering.md`](rendering.md) | Guest frames, CSP, injected content, appearance tokens, previews, Markdown |
| [`events.md`](events.md) | Watching, invalidations, generations, coalescing, health |
| [`cli.md`](cli.md) | The `artidir` command, its reports, and exit codes |
| [`mcp.md`](mcp.md) | The MCP host: transports, tools, MCP Apps resources, security |
| [`limits.md`](limits.md) | Every numeric cap in one table |
| [`conformance.md`](conformance.md) | The corpus format and how each host runs it |

Machine-readable companions:

| File | Purpose |
|---|---|
| [`schemas/arti.v2.schema.json`](schemas/arti.v2.schema.json) | JSON Schema for `arti.json` v2 |
| [`schemas/run.v1.schema.json`](schemas/run.v1.schema.json) | JSON Schema for an agent's run record ([`format.md` §3.2](format.md#32-run-records)) |
| [`schemas/outbox.v1.schema.json`](schemas/outbox.v1.schema.json) | JSON Schema for a file of an app's outbox ([`format.md` §3.5](format.md#35-the-outbox-its-receipts-and-what-waits)) |
| [`schemas/receipts.v1.schema.json`](schemas/receipts.v1.schema.json) | JSON Schema for the outbox's receipts file (the same section) |
| [`schemas/waiting.v1.schema.json`](schemas/waiting.v1.schema.json) | JSON Schema for an app's waiting file (the same section) |
| [`schemas/api.v1.json`](schemas/api.v1.json) | Core API method table; the source for the generated Rust types and Swift client (the MCP tools' inputs are [`mcp.md` §3](mcp.md#3-tools)'s) |
| [`schemas/report.v1.schema.json`](schemas/report.v1.schema.json) | CLI `check` report |
| [`schemas/doctor.v1.schema.json`](schemas/doctor.v1.schema.json) | CLI `doctor` report |
| [`schemas/usage.v1.schema.json`](schemas/usage.v1.schema.json) | CLI `usage` report |
| [`examples/`](examples/) | Valid and invalid manifests, run records (`runs/`), and outbox, receipts, and waiting files (`shapes/`), used by tests and by `docs_check.py` |

A change to any shape here MUST update the matching schema, the conformance
cases that cover it, and — if it breaks compatibility — the version rules in
[`ARCHITECTURE.md` §12](../ARCHITECTURE.md#12-versioning-and-evolution).
