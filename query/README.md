# query

`artidir-query`: runs one read-only statement on one SQLite database, and
ends. Decision:
[61. Databases an app reads](../docs/decisions.md#61-databases-an-app-reads).
What an app may ask of it is in
[`spec/bridge.md` §4](../spec/bridge.md#4-tools).

- `artidir core` starts one for each `arti_query` the core allowed
  (`hosts/cli/src/query.rs`), and nothing else starts it. It links
  `artidir-base` and SQLite, and no other crate of the workspace.
- It takes no argument, and is given no environment. It reads one JSON
  request on standard input to its end, writes one line of JSON, and exits
  `0`; `2` when what it read is no request.

  ```jsonc
  { "path": "/…/readings.db", "device": 16777234, "inode": 8812, "sql": "select …", "params": [] }
  { "columns": ["city"], "rows": [["Rome"]], "truncated": false }
  { "error": "sql", "message": "no such table: reading" }
  ```

- `path` is the file with every link followed, and `device` and `inode` are
  what the core saw there. It opens the file read-only and by its plain
  path, never as a URI; follows no link; and answers `replaced` when another
  file is at the path before the statement or after it.
- A statement may select, read a column, call a function of SQLite's own
  but two, `load_extension` and `fts3_tokenizer`, and recurse; an
  authorizer denies the rest, and the answer is `not_a_read`. The
  connection is defensive, the database's own schema is not trusted, and no
  other database can be attached.
- It is bounded by [`spec/limits.md`](../spec/limits.md)'s `Query…` rows,
  256 MiB of memory for SQLite, and 64 MiB for one value. What starts it
  ends it if it outlives `QueryMaxMs` by a second, or its request was
  stopped.
- It reads every row it answers with, closes the database, and then answers,
  so a slow reader of the answer holds no lock.
- It never opens a database as `immutable`: its program is still writing.
- It writes nothing. SQLite itself may make the `-wal` and `-shm` files
  beside a database in WAL mode, as any reader of one does.

| `error` | What it says |
|---|---|
| `not_a_read` | more than one statement, or one that does more than read |
| `sql` | SQLite refused the statement or its values; `message` has its words |
| `timed_out` | past `QueryMaxMs` |
| `locked` | its program held it past `QueryBusyMs` |
| `needs_recovery` | its program's last write was cut short, and only a writer can mend it |
| `denied` | the system lets this user not read the file, or not keep the index of a WAL database in its folder |
| `not_a_database` | the file is no database, or a damaged one |
| `replaced` | another file is there now |
| `failed` | the disk failed |

`cargo test -p artidir-query` runs it over databases it makes.
