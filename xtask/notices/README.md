# Kept license texts

`cargo xtask gen` writes the third-party notices of `artidir`,
`artidir-keys`, `artidir-query`, and `artidir-run`,
[`hosts/cli/ThirdPartyNotices.txt`](../../hosts/cli/ThirdPartyNotices.txt)
([`xtask/src/notices.rs`](../src/notices.rs)): every crate one of them
links, as it is built for macOS and for Linux, with its license texts. Most texts come from the
files each crate ships. This folder keeps the rest, each copied from its
repository at the tag of the version in use, unchanged but for blank lines
at its end:

| Folder | Used for | Source |
|---|---|---|
| `jsonschema-rust-v0.58.2/` | `jsonschema-regex` and `jsonschema-value` 0.58.2, which ship no license file | `LICENSE` of github.com/Stranger6667/jsonschema at tag `rust-v0.58.2`, the same text the `jsonschema` crate ships |
| `simd-v0.8.0/` | `uuid-simd` and `vsimd` 0.8.0, which ship no license file | `LICENSE` of github.com/Nugine/simd at tag `v0.8.0` |

`cargo xtask check` fails when the file is stale, when a crate ships no
license file and has no text here, and when a row of
`CRATES_WITHOUT_TEXTS` names a version no longer linked or a crate that
now ships its own. When it does, copy the text from the repository at the
new tag, update the table in `notices.rs` and the one above, and run
`cargo xtask gen`.

The file lists those four programs alone. Whatever ships one carries the
file with it, beside the Rust standard library's notices from the
toolchain that built it; the release for Linux carries musl's too, which
is linked into it. A window lists what it links itself, in a file of its
own
([decision 42](../../docs/decisions.md#42-repositories)).
A release of the programs for another system adds that system's target to
`TARGETS` in `notices.rs`.
