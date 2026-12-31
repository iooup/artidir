# core

The `artidir-core` crate: the Rust library that owns every rule
([decision 22](../docs/decisions.md#22-rust)). Hosts reach it only through
`core/rpc`. Module list, responsibilities, and dependency rules:
[`ARCHITECTURE.md` §4](../ARCHITECTURE.md#4-core-modules-and-dependency-rules).

Rules that are easy to break:

- Only `core/fsroot` touches the filesystem: the secure roots of
  `artidir-fs`, under that name, and the watcher of a root; no `std::fs`
  call on a user path anywhere else.
- `base/ref`, `core/scope`, and `core/policy` are pure; the core uses
  what it shares with the companions, in `artidir-base`
  ([decision 56](../docs/decisions.md#56-shared-crates)),
  under the modules' own names.
- The crate exports only `rpc`, the API types, `limits` (which it takes
  from `artidir-base`), and `report` (and `fuzz`, only under
  `cfg(fuzzing)`).
- Unsafe code is denied; only the audited `sys` module of `artidir-fs`
  (`fs/src/sys.rs`) may allow it (`cargo xtask check` enforces this).
- Synchronous: no async runtime. Every I/O function takes a `Ctx` first.
- No `unwrap`, `expect`, or `panic!` outside tests; the dispatcher still
  catches panics per request.
- Depends only on the allowlist in `docs/dependencies.md`; `cargo xtask
  check` fails otherwise.
- Tests never depend on directory read order; sort explicitly.

## Fuzzing

`core/fuzz/` holds the fuzz targets, a separate crate with its own
workspace, because `cargo fuzz` needs a nightly toolchain: `ref_parse`
(Refs), `pattern_match` (patterns and folding), and `manifest_parse`
(manifests). Each calls an entry
point in `core/src/fuzz.rs`, which checks the same invariants as the
property tests. From `core/`:

```bash
cargo +nightly fuzz run ref_parse -- -max_total_time=120
```

The corpus and any crash artifacts stay local (`core/fuzz/.gitignore`).

## Benchmarks

The core's benchmarks are ignored tests, run in release mode:
`store::bench`, `search::bench`, `history::bench`, `handlers::bench`,
`watch::bench`, and, on macOS, `seen::bench`. The head of each says what it
times, and [`docs/performance.md`](../docs/performance.md) how to run them
and what they gave, those of the last two in words alone.
