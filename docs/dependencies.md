# Dependencies

Adding a production dependency outside this list needs an entry in
[`decisions.md`](decisions.md). Development
tools may be added in the change that needs them, recorded here in the same
commit. Pin exact versions in `Cargo.lock` (committed) and `package.json`,
and upgrade deliberately, one dependency per commit, with the full gate. A Rust dependency's version is named once: in the
root `Cargo.toml`'s `[workspace.dependencies]` when more than one list
names it (two crates, or a crate's dependencies and its dev-dependencies),
else in the one crate that uses it; each crate names the features it uses.

The versions named here are the ones first chosen; the lock files hold
the pins.

A change to `Cargo.lock` changes the third-party notices the `artidir`
and `artidir-query` programs carry: run `cargo xtask gen`; a crate that ships no license
file needs its text kept in [`xtask/notices/`](../xtask/notices/README.md).
Review the notices' diff with the dependency's.

A window lists what it builds on in its own repository, under the same rule,
with its pins and the notices of its packages. The Mac app's Swift
packages are listed there.

## Rust ([decision 22](decisions.md#22-rust))

| Crate | Used by | Why |
|---|---|---|
| Rust toolchain, edition 2024, pinned in `rust-toolchain.toml` | all Rust code | `cargo fmt`, Clippy, `cargo test` |
| `serde`, `serde_json` (feature `raw_value`) | `artidir-core`; both also in `artidir-channel` for the helper channel's envelopes, in `artidir` for the reports, and in `artidir-base` for a key's exact text, an object's members as a manifest reads them, and an agent's card; `serde_json` in `artidir-mcp` for tool results and exact argument text, in `artidir-run` for the `artidir` command's reports, its list, and the card it reads and writes, in `artidir-keys` for its bindings, its log, and its reports, and in `artidir-query` for its request and its answer | JSON-RPC and manifests; `RawValue` keeps a JSON value's exact text ([`spec/refs-and-storage.md` §5.4](../spec/refs-and-storage.md#54-json-values-from-tools)) |
| `cap-std` | `artidir-fs`; `core/fsroot`, for the watchers that compare what a folder holds: the kqueue the core watches with on iOS, and its FSEvents watcher on macOS | a `Dir` capability per root: symlink-safe resolution inside it, and its descriptor |
| `rustix` | `artidir-fs`; `core/fsroot`, with its `process` feature; `artidir-keys`, with its `fs`, `process`, and `termios` features and never `net` | no-replace rename (`renameatx_np` `RENAME_EXCL` / `renameat2` `RENAME_NOREPLACE`), `flock`, `F_FULLFSYNC`, `F_GETPATH`, and, with its `process` feature, `geteuid` for a secret file's owner and the descriptor limit; with its `event` feature, the kqueue the core watches with on iOS (its `kevent` calls in `fs/src/sys`); `F_BARRIERFSYNC`, `F_GETPATH_NOFIRMLINK`, `getattrlistat` for the name a folder keeps for an entry, `setiopolicy_np`, and the ACL calls a secret file needs on macOS (`acl_get_fd_np`, `acl_set_fd_np`), which it does not wrap, are declared in `fs/src/sys`; for `artidir-keys`, its folder opened once and its files relative to it without following a link, `flock`, the process group it ends `curl` with, `geteuid`, and the terminal it reads a key at without echo |
| `sha2` | `core/store`, `core/history`, `core/diag`; `artidir-run` | `sha256:` revisions, and the digests that key history's markers and the diagnostics' entries, with hardware acceleration on Apple silicon; the digest of an enabled agent's folder ([decision 51](decisions.md#51-the-companion)) |
| `notify` | `core/fsroot` (the watcher of a root, for `core/watch`) | FSEvents on macOS, inotify on Linux. `8.2.0` with its default features (FSEvents, no kqueue); on Linux it brings `inotify` without its async stream, so the core never reaches `tokio`. Not built for iOS, which has no FSEvents: its kqueue names entries it guesses, so the core watches there with a kqueue of its own, for the iOS app ([`events.md` §1](../spec/events.md#1-what-is-watched)) |
| `jsonschema` | `core/schema`; `core/report`, which keeps the validators `core/schema` compiles, one per schema, while it checks an app's `data/` | JSON Schema 2020-12 validation of `data/` files ([decision 7](decisions.md#7-data-schemas)); no remote `$ref`. Pinned `=0.58.2` with default features off, so it can fetch nothing (no HTTP or file retrieval); `$ref`s resolve through the core's own retriever, and `pattern` runs on the `regex` engine |
| `regex` | `core/scope`, `core/report`, `core/rpc` | glob patterns compiled to linear-time matchers, the scan for secrets in an agent's folder, and the `pattern`s of the API's params |
| `unicode-normalization`, `caseless` | `core/scope`, `core/search` | NFD and case folding for denied names and search ([decision 15](decisions.md#15-file-identity), [`api.md` §3](../spec/api.md#3-methods)) |
| `rmcp` (Tier 1; 2026-07-28 stateless) | `artidir-mcp` only | MCP transports; no MCP Apps helpers, so `_meta.ui` is written by hand. Pinned `=3.11.0` with default features off and `server`, `transport-io`, and `transport-streamable-http-server` on (no macros, no HTTP client, no auth); `client` only in its tests. It serves 2026-07-28 stateless clients and negotiates `initialize` down to 2025-11-25 for older ones |
| `hyper` (`server`, `http1`), `hyper-util` (`tokio`), and `http`, `http-body-util`, `bytes` | `artidir-mcp` only | run rmcp's Streamable HTTP service for `artidir mcp --http`: HTTP/1.1 on loopback, no TLS, no HTTP/2, no client ([decision 30](decisions.md#30-http-for-mcp)); `hyper`'s `client` only in its tests |
| `tokio` | `artidir-mcp` only | the runtime `rmcp` needs; the core never sees it. `1.53.3` with `rt-multi-thread`, `net`, `sync`, and `time` (plus `macros` and `io-util` in tests); core calls run on its blocking pool |
| `clap` | `artidir` only | the command line |
| `rusqlite` (features `bundled`, `hooks`, `limits`) | `artidir-query`, and the `artidir` command's tests, which make a database for it to read | SQLite, to read ([decision 61](decisions.md#61-databases-an-app-reads)). `0.44.0`, default features off: `bundled` builds the one SQLite its crate carries, on a Mac and on Linux alike; `hooks` gives the authorizer and the progress handler, and `limits` SQLite's own bounds; `load_extension` stays off |
| `rustls` | `artidir` only | TLS 1.3 at the device listener ([decision 40](decisions.md#40-devices)); its client side in the tests. `0.23.49` with default features off and `ring` and `std` on: no TLS 1.2, no log. It blocks no thread and opens no socket of its own |
| `ring` | `artidir` only | the listener's P-256 key: making it, its fingerprint, and the signature of its certificate, whose few fields artidir writes itself; and `rustls`'s cryptography |

`artidir-core` may depend only on the crates above whose "Used by" column
names `artidir-core` or a `core/…` module, and `artidir-base`,
`artidir-fs`, `artidir-run`, `artidir-keys`, and `artidir-query` only on
those whose column names them. `artidir-core`, `artidir-base`, and
`artidir-fs` may also use, in their tests, the development tools below. Which
crates of the workspace each one links,
and which link it, is in
[`ARCHITECTURE.md` §3](../ARCHITECTURE.md#3-containers) and
[§4](../ARCHITECTURE.md#4-core-modules-and-dependency-rules).
`artidir-keys` links no
network code: no crate that carries any, and `rustix` without its `net`
feature, for it starts the system's `curl` and keychain tools instead
([decision 53](decisions.md#53-keys)). Only
`hosts/cli/src/query.rs` names `artidir-query`, to start it
([decision 61](decisions.md#61-databases-an-app-reads)).
`cargo xtask check` enforces each.

Development tools: `proptest` (property tests), `insta` (golden reports), `artidir-conformance` (the conformance runner),
`cargo-fuzz` with `libfuzzer-sys` (fuzz targets in `core/fuzz/`, run on
nightly by hand; `script/verify.sh` checks that they compile), `cargo-deny`
(licenses, advisories, and sources, by [`deny.toml`](../deny.toml); the Linux run's image carries it), `serde_json` (for `xtask` to read `cargo metadata`),
`sha2` in `xtask` (the digest each generated skill reference carries of its
source), and `regex` in `artidir`'s tests. `artidir-conformance`
(`conformance/runner`, never shipped) is the runner every host's
conformance tests share; it uses `regex`, `serde`, `serde_json`, and
`sha2`. `cargo xtask check` reads the tools `artidir-core` may use in its
tests from this paragraph's first line.

## Kit (@artidir/client) and the guest-host page

Zero runtime dependencies. The kit must stay small enough for the hosts to
inject into every guest (target ≤ 10.5 KB minified); it is embedded in the
`artidir` binary, which places it ([decision 25](decisions.md#25-guest-client)).
A member that would take it past 10,752 bytes is a module of its own,
placed only into a page that needs it, as the storage layer is.
The guest-host page is markup and a relay script held as constants in the
desktop host, with no dependency of its own; that host's tests cover it.

| Tool | Why |
|---|---|
| Node.js's own test runner (`node --test`) and `node:vm` | The kit's tests run the client in a context of its own against a scripted host: no test dependency |
| `esbuild` `0.28.2` (development only, pinned in `kit/package-lock.json`) | Minifies the client into the committed `kit/dist/`, which the core embeds, so building artidir needs no Node.js; a test rebuilds it and compares |
| `hosts/mcp/dev/http-relay.mjs` (Node.js built-ins only) | A development relay from Streamable HTTP on loopback to `artidir mcp --stdio`, so the ext-apps `basic-host`, which runs in a browser, can reach the MCP host: `--http` refuses browsers by design (no CORS allowance, a bearer token). Not shipped |
| ext-apps `basic-host` at tag `v2.0.0` (fetched for a manual check, never vendored) | The reference MCP Apps host the manual checks run in |

The kit installs with no dependency's lifecycle script: `kit/.npmrc` sets
`ignore-scripts`, and `script/verify.sh` passes `--ignore-scripts` as well.
esbuild needs none of its own. Its `postinstall` checks the platform
binary that npm installs as an optional dependency, swaps its launcher for
it, and fetches the binary from the registry itself when that dependency
is missing. With scripts off, a missing binary fails the kit's tests, which
rebuild `dist/`, rather than being fetched. The same file saves every
version exactly and has npm choose no release younger than two days
(`min-release-age`, which an older npm ignores). A release younger than
that, such as a security fix out today, installs with
`--min-release-age=0` on that one command. `cargo xtask check` holds
`ignore-scripts`, `save-exact`, and an exact version for every dependency
in `kit/package.json`. A new dependency that cannot work without its
script needs its own row here, with the reason.
