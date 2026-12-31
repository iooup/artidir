# The Swift client

The API of [`spec/api.md`](../../spec/api.md) in Swift, for a window written
in Swift, and the tables and the outcomes of the rule that shows text a
person reads.

| File | What it is |
|---|---|
| `API.swift` | The API's types and its method table. `cargo xtask gen` writes it from [`spec/schemas/api.v1.json`](../../spec/schemas/api.v1.json): edit the schema, never this file. `cargo xtask check` fails when it is not what the generator would write, and `cargo xtask gen` refuses a schema that would give two of its types one name. `script/verify.sh` typechecks it with `JSONValue.swift` and `TextTables.swift` (`swiftc -typecheck clients/swift/API.swift clients/swift/JSONValue.swift clients/swift/TextTables.swift`) where `swiftc` is on the path. |
| `JSONValue.swift` | The JSON value those types use where the schema leaves an object free. Written by hand, here. |
| `TextTables.swift` | The tables of the rule that shows text a person reads ([`spec/cli.md` §2](../../spec/cli.md#2-reports)), the ones the core runs. `cargo xtask gen` writes it from the Unicode data in [`xtask/unicode/`](../../xtask/unicode/README.md): edit the data or the generator, never this file. `cargo xtask check` fails when it is not what the generator would write, and `script/verify.sh` typechecks it with the two files above. A window that shows text a person reads judges it with these tables, and with no list of characters of its own. |
| `TextVectors.txt` | The outcomes of that rule, case by case: each case's code points in hex, each with its fate, `+` kept or `-` written out, and what the escape, the cleaning, and the keeping make of its text, as its header says. `cargo xtask gen` copies it from [`base/src/text/vectors.txt`](../../base/src/text/vectors.txt), which the core's tests read: edit that file, never this one. `cargo xtask check` fails when it is not that copy. A window's tests run its rule on each case. |

No window owns this folder
([decision 42](../../docs/decisions.md#42-repositories)),
and nothing here builds on its own. A window compiles a copy of each file,
checks that its copy is this file byte for byte, and never edits the copy:
a change is made here or in the schema, and the copies follow. Each
window's own README says how it takes and checks its copies.
