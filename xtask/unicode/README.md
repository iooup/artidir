# Unicode data

`cargo xtask gen` makes the tables of the rule that shows text a person
reads ([`spec/cli.md` §2](../../spec/cli.md#2-reports)) from these files
([`xtask/src/unicode.rs`](../src/unicode.rs)). It writes them in Rust for
`artidir-base`, [`base/src/text/tables.rs`](../../base/src/text/tables.rs),
and in Swift beside the Swift client,
[`clients/swift/TextTables.swift`](../../clients/swift/TextTables.swift),
so the core and the windows run one table. Nothing is fetched when
anything is built.

| File | What the tables take from it | Source |
|---|---|---|
| `UnicodeData.txt` | Each character's canonical combining class (9 is a virama), general category (Cc, Zl, and Zp are never kept; Mn, Me, and Cf are transparent where `ArabicShaping.txt` does not list them; L is a letter), and name (the interlinear annotation characters are never kept) | `https://www.unicode.org/Public/18.0.0/ucd/UnicodeData.txt` |
| `DerivedCoreProperties.txt` | Default_Ignorable_Code_Point, its reserved code points included | `https://www.unicode.org/Public/18.0.0/ucd/DerivedCoreProperties.txt` |
| `ArabicShaping.txt` | Each listed character's Joining_Type | `https://www.unicode.org/Public/18.0.0/ucd/ArabicShaping.txt` |
| `emoji-data.txt` | Extended_Pictographic, and Emoji_Modifier, the skin tones | `https://www.unicode.org/Public/18.0.0/ucd/emoji/emoji-data.txt` |
| `emoji-variation-sequences.txt` | The characters with emoji variation sequences, each with both U+FE0E and U+FE0F | `https://www.unicode.org/Public/18.0.0/ucd/emoji/emoji-variation-sequences.txt` |
| `emoji-test.txt` | The bases of the fully-qualified keycaps, and the fully-qualified flags that are tag sequences: their base and tags. `artidir-base`'s tests hold every fully-qualified line to the rule: each is kept whole | `https://www.unicode.org/Public/18.0.0/emoji/emoji-test.txt` |
| `license.txt` | The Unicode License V3, under which the files and the tables made from them are used | `https://www.unicode.org/license.txt` |

One list is in no data file: the six consonants and viramas that a
zero width joiner after them makes a letter of, which Unicode later
encoded as one character, the Bengali khanda ta and the five Malayalam
chillus of Table 12-43. The generator holds it, citing where chapter 12
of The Unicode Standard names each sequence, checks it against
`UnicodeData.txt`, and writes it with the tables.

Each file is kept byte for byte as Unicode published it for version
18.0.0. The generator holds each data file to its SHA-256 digest and
each that names its version to it: 18.0.0, or Emoji 18.0 for
`emoji-test.txt`, and `cargo xtask check`
fails when a table differs from what it would write now. The comments of
`emoji-data.txt` and `emoji-test.txt` show each emoji as Unicode wrote
them, with its U+FE0F, joiners, and tags; nothing reads a comment. `.gitattributes` keeps git from changing a
file's line endings or reporting its trailing spaces.

To move to a new version of Unicode, replace every file with that
version's, change `VERSION`, `EMOJI_VERSION`, and the digests in
`xtask/src/unicode.rs`,
name the version where `spec/cli.md` §2 names it, and run
`cargo xtask gen`. The program's third-party notices name the
data and carry `license.txt` ([`xtask/notices/`](../notices/README.md)).
