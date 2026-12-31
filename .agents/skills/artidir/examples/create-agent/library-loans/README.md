# Library loans

Every Sunday this agent adds the books its user borrowed from the library to
the Reading shelf of their reading list, `apps/reading/data/board.json`.

| | |
|---|---|
| Runs | A script on this Mac, started weekly by a `launchd` agent the user installed |
| Writes | `main:apps/reading/data/board.json`: a card on the `reading` shelf for each new loan, `{ "id", "title" }`, keeping every card already there |
| Expects | A write at least every seven days (`P7D`) |
| Uses | The library's website, asked through `artidir-keys send` with the user's library card number, bound to the library's host |

It reads the board with `artidir get apps/reading/data/board.json --json`,
adds what is new, and writes it with `artidir put … --base <revision>`. A
`conflict` means the user changed the board meanwhile: it reads again and
adds its cards to what is there.
