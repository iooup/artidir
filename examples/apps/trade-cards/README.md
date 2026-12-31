# Trade Cards

A one-person journal of trades, laid out as a strip of cards: the chart's
screenshot on top, what you saw under it, and the prices in a small grid that
give R and the profit or loss. There is a tab for each month, and the last
card is always blank, so typing in it adds a trade. The page never places an
order and reads no market: it holds what you write and the pictures you save.

The trades here are examples, and every price is invented. Delete them card
by card, or ask your agent to empty the journal.

## Data

| File | Holds | Written by |
|---|---|---|
| `data/days/YYYY-MM-DD.json` | One file per trading day: `{ "version": 1, "date", "trades": [<trade>] }`, checked by `schemas/day.v1.json`. A day with no trade left has no file | the page |
| `data/settings.json` | `{ "version": 1, "instruments": [{ "symbol", "name", "tickSize", "tickValue" }], "setups": [<id>], "mistakes": [<name>], "months": ["YYYY-MM"], "example"?: false }`, checked by `schemas/settings.v1.json`. `tickValue` is dollars per tick; a point is worth `tickValue ÷ tickSize`. `months` are tabs opened before any trade landed in them. `example` is there, as `false`, once the user deleted the example trade | the page |
| `shots/*` | Screenshots (PNG, JPEG, WebP, GIF) the user saves there. The page only reads them; a trade keeps their names | the user |

A trade is `{ "id", "kind": "trade" | "skip", "symbol", "side": "long" | "short",
"qty" }` with any of `time` (`HH:MM`), `setup`, `entry`, `stop`, `target`,
`exit`, `r` (typed only when the prices cannot give it), `pnl` (shown only
when the prices cannot give it), `plan` (`true` followed, `false` not),
`grade` (`A`–`C`; `D` is read), `mistakes` (up to six), `notes` (up to
2,000 characters), `tags` (words without `#`), `shots` (up to eight paths such
as `shots/Screenshot 2026-09-28 at 09.44.10.png`), `createdAt`, and
`updatedAt`. Members the page does not know are kept when it saves.

- **R** is `(exit − entry) ÷ |entry − stop|`, negated for a short; a trade
  with neither an exit nor a typed R is open. **P&L** is the points times
  `qty` times the instrument's point value; a symbol the settings do not list
  is a stock, a dollar a point, unless the trade carries a `pnl`. A skip is a
  setup seen and not taken: it counts as a number, never in R.
- **An empty journal** opens with one example trade, drawn by the page with
  its picture. It is neither saved nor counted until it is edited; then it is
  a trade like any other, with the id `example`. Once deleted it stays away.

A script, or an agent reading a broker's export, can add a day by writing its
file in this shape with `artidir put … --by <name>`, on the revision it read;
the page shows it when the file changes. The journal is private: say what
leaves the machine before a model reads it.

## Using it

- **Editing.** Click a field and type. A value that cannot be read gets a red
  outline and reverts. The symbol is typed, any symbol, with those already
  used suggested; Long and Short are two buttons; the type and the plan switch
  on a click; the grade is the stamp on the screenshot, which cycles A, B, C
  or takes the letter typed.
- **The note** grows with its text; **+ Why**, **+ Exit**, and **+ Lesson**
  start a line, and a `#word` in it joins the tags.
- **Screenshots.** Point macOS at this app's `shots` folder once (⌘⇧5 →
  Options → Save to → Other Location). A card then offers the screenshot
  taken nearest its time, within 45 minutes, that no other trade holds.
- **Delete** is the × at the bottom of a card, with an eight-second Undo.
- **Shortcuts.** `N` blank card · `/` search · `↵` same field on the next
  card · `⇧↵` the previous one · `⌘↵` from a note, the next note · `Esc` leave
  the field · `← →` with the strip focused, move along it.

## Changing it

Keep the app in one file, one file per day, and the schemas in step with the
data. Run `artidir check --strict` on this folder, then `artidir open` and
`artidir logs` to see it run.
