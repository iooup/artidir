# Performance

What the paths artidir is used through cost: the latest number for each, how
to take it again, and what the numbers say of the code. The budgets are
[`ARCHITECTURE.md` §10](../ARCHITECTURE.md#10-performance-budgets)'s. When a
path is measured again, its row and its run are replaced.

Every row names its [run](#the-runs) by a letter, since a number holds for
that run's day, machine, and load. Two rows from different runs are not a
comparison. Numbers in the tables are medians, in milliseconds; a range is
that of several rounds' medians.

## Against the budgets

| Path | Budget | Median | Run |
|---|---|---|---|
| Cold start to interactive shell: a new helper, the shell's models read, and the window's first frame | < 1.0 s | 34.8 (p90 37.6) | W |
| Core helper round trip, `core.hello` | < 5 ms | 0.11 (p90 0.16) | W |
| `catalog.list` of a 1,000-entry folder, in process | < 50 ms | 3.3 | D |
| The same, through the helper and decoded in the shell | < 50 ms | 14.0 (p90 15.1) | W |
| Search names in a 10,100-entry index, warm | < 30 ms | 0.096–0.097 | S |
| The same, an Arabic query | < 30 ms | 0.054–0.063 | S |
| Palette: typed to results shown | < 30 ms | 0.32 (p90 0.43) | W |
| Content search, 1,000 × 20 KB Markdown, found nowhere, read on one thread (a search reads on four) | < 300 ms | 235 | D |
| Open a 500 KB single-file app to first guest paint, warm container | < 250 ms | 56.5 (p90 57.6) | W |
| `arti_read_many`, 1,000 × 1 KiB JSON files under one schema, in process | < 300 ms | 40.6 | D |
| The same, no schema | < 300 ms | 41.0 | D |
| Save acknowledgement, 1 MiB: storage's share, history on | < 100 ms | 6.6–8.3 (p95 15.3) | S |
| External change to guest refresh | < 200 ms | not measured | — |
| `catalog.agents` again, no file it shows changed | no file digested again | held by a test of the core, not timed | — |
| Idle CPU with 5 guests mounted | ~0% | not measured | — |

## Other paths

| Path | Median | Run |
|---|---|---|
| **The window** | | |
| Launch of the packaged app by a link, to its first window on screen | 340 (p90 387) | L |
| The same, to the linked app's first save on disk | 1,280 (p90 1,295) | L |
| A new helper's first answer | 6.86 | W |
| The library's folder of 1,000 entries and its 10 folders, read and grouped | 22.5 | W |
| That folder's first frame | 17.3 | W |
| **Storage** | | |
| Read and digest, 1 KiB | 0.012–0.013 | S |
| Read and digest, 1 MiB | 0.40–0.49 | S |
| Read and digest, 50 MiB (`ReadMaxBytes`) | 21.1–25.4 | S |
| Digest alone, 50 MiB | 18.2–21.6 | S |
| 1,000 files of 1 KiB in a folder of the root, each read once | 37.5–43.0 | S |
| Replace 1 KiB, history on, temporary file ordered (`F_BARRIERFSYNC`) | 5.5–6.4 | S |
| Replace 1 KiB, history on, temporary file full (`F_FULLFSYNC`) | 10.0–10.9 | S |
| Replace 1 MiB, history on, temporary file ordered | 6.6–8.3 | S |
| Replace 1 MiB, history on, temporary file full | 11.8–12.0 | S |
| Replace 1 MiB, history off, temporary file ordered | 6.5–7.5 | S |
| Decode base64, 10 MiB of bytes | 11 | U |
| **The search index** | | |
| Build it for 10,100 entries, cold | 30.8 | D |
| Search names after one file changed | 2.1 | U |
| **An app's state** (`app.state`) | | |
| 1,000 × 1 KiB JSON files under one schema, nothing kept | 31.6 | D |
| The same, unchanged since the last answer | 26.2 | D |
| 1,000 × 1 KiB JSON files, no schema, nothing kept | 31.4 | D |
| The same, unchanged since the last answer | 27.2 | D |
| 100 × 300 KiB JSON files under one schema, nothing kept | 113 | D |
| The same, unchanged since the last answer | 3.3 | D |
| **Agents and history** | | |
| `catalog.agents`, 20 cards with one fill each, after one file changed | 78 | U |
| The same, with the index kept | 59 | U |
| `catalog.agents` at `HistoryMaxRecords`, one of 11 fills without a record | 35 | H |
| Who wrote 10 fills, every one recorded | 27 | H |
| Who wrote 11 fills, one without a record | 29 | H |
| `history.list` of a Ref without a record | 32 | H |
| List the activity folder | 31 | H |
| List 40,000 kept bytes with sizes and dates | 87 | H |
| A prune after the busy files' writes, 40,000 kept bytes | 159 | H |

## What the numbers say

### Storage

- **Keep the ordered flush of the temporary file**
  ([`spec/refs-and-storage.md` §5.1](../spec/refs-and-storage.md#51-replace)
  step 5). A full flush there costs 4–5 ms more a save and adds nothing: the
  full flush of the folder after the rename reaches the drive's cache for
  both.
- **That one full flush is most of a save.** The bytes written matter little
  until the megabytes, and history, which writes the previous bytes without
  a flush of its own, is within the noise.
- **Hashing is about 85 % of a large read**, at about 2.5 GB/s. A revision is
  never derived from metadata, so this cost stays; it matters only near
  `ReadMaxBytes`.
- **A file is looked up in its folder, not from the root.** At the depth of
  an app's data, four or five folders down, looking up an entry from the
  source's root takes about 40 µs, and in the folder that lists it about
  2.4 µs. So a listing looks up its entries in their folder, and a walk
  opens a file in the folder it left open; with 1,000 small files opened
  from the root instead, `app.state` took 156 ms where it takes 31. Only a
  symlink is looked up from the root, since it may reach anywhere in it.

### Answers

- **An answer learns what an app is once** (`schema::Memo`): its manifest is
  read and each schema compiled once for all the files it judges, so a
  schema adds almost nothing. Nothing of that outlives the answer, and a
  write is checked against the manifest and the schema on disk.
- **A state kept saves reading and judging a file, not opening it.** That is
  nearly all of the answer for large files, and 4 or 5 ms of about 31 for
  1,000 small ones. The dispatcher keeps at most 4,096 states, of every app,
  and forgets them all past that. `arti_read_many` returns the bytes, so it
  reads them each time.
- **The shell decodes only a line's address and id to route it**, and a
  notification's params. Decoding a 1,000-entry listing whole to find its id
  took 18 of its 32 ms.
- **Opening an app is mostly moving its entry.** Of the 56.5 ms for 500 KB,
  `guest.open` with its decoding is about 21, handing the document to the
  container and mounting it about 22, and the first paint 6.

### Search

- **What follows a change is the size of its folder, not of the source.** The
  index is built whole when the helper first needs it, once its kept copy
  passes `SearchSnapshotMaxAgeSecs`, and where a change cannot be told
  apart: the source's top folder, more than 64 folders at once, a source
  with a symlink or past a scan's bounds, or events the system lost.
- **A content search costs by the bytes it reads.** It reads on four
  threads, and folds the ASCII of a line without the Unicode tables. Arabic
  text costs no more than English.

### History and the watch

- **A look-up reads only the records whose names may be its Ref's.** A
  record's name marks its Ref and the bytes it kept; without the marks, one
  fill no record holds opened all 40,000. A record read is always checked
  whole.
- **The prune reads only the records of crowded Refs**, past
  `HistoryMaxVersions`, and counts the rest from their names. It runs inside
  the write that finds it due, once every ten minutes across processes:
  about 0.16 s at the cap, most of it the listing of the kept bytes.
- **The watch's record of a write is noise beside the write's flush**: 0.3 µs
  beside about 5 ms (R). Past 4,096 paths the oldest successes go down to
  3,072 at once, so one write in 1,025 to a new path pays about 0.1 ms for
  the others, under the lock of its folder.
- **An event costs about 20 µs, and one it drops on APFS about 23, whatever
  the folder holds** (E). The folder is asked for the name it keeps
  (`getattrlistat`, which opens nothing). On volumes other than APFS and
  HFS+ its names are read instead, so a burst of one event for each of 4,096
  files, 0.10–0.15 s on APFS, takes 2.8–3.0 s.
- **A folder is listed before the watch's state is taken**, on the
  subscribing thread; the first watch, under the state, is all another
  source's events wait for. A watcher started again after a failure lists
  its folders under the state. One source remembers at most 65,536 entries,
  about 10 MB.

## Not measured

- **The moment the sidebar answers in the packaged app.** W times the
  shell's start inside a test process, its window never on screen, and L
  times the packaged app from outside; the cold-start budget holds by
  inference between them.
- **The whole of a save and of `arti_read_many`.** JSON and schema checks on
  a save, and the bridge and the envelope on both, come on top of the rows
  above.
- **A launch from the Dock or the Finder, the first launch after installing,
  and the signed and notarized build.**
- **`catalog.agents` on a workspace in use that has a history.**
- **Linux**, whose only machine here is virtual, so its disk timings say
  nothing of real hardware; cold file caches; spinning disks, network
  volumes, and synced folders; a debug build; and a quiet machine.

## The runs

Max is a Mac with an Apple M4 Max of 16 cores, and Pro one with an Apple M4
Pro of 14. Files are on APFS on the internal SSD and in the page cache, and
every build is a release build.

| Run | Day | Processor, macOS | Load average | Rounds | Taken with |
|---|---|---|---|---|---|
| S | 2026-09-28 | Max, 27.0 | not recorded | three | `store::bench`, `search::bench` |
| W | 2026-09-29 | Max, 27.0 | about 4 | 30 of each path, 60 of the fast ones, 600 round trips | the Mac app's measuring script |
| L | 2026-10-04 | Pro, 27.0.1 | about 6 | 30 launches after one not counted | the Mac app's smoke script |
| H | 2026-11-07 | Pro, 27.2 | 7–9 | 20, and 10 for the prune | `history::bench` |
| D | 2026-12-20 | Pro, 27.2.1 | 5–9 | the median of five rounds' medians | `handlers::bench`, `search::bench` |
| R | 2026-12-20 | Pro, 27.2 | 5–9 | three | `watch::bench` |
| E | 2026-12-21 | Pro, 27.2.1 | 10–11, and 4–6 where names are read | three | `seen::bench` |
| U | 2026-12-23 | Pro, 27.2.1 | 5–8 | 20 changes in one helper, seven for base64 | by hand, below |

**The core's benchmarks** are ignored tests that print Markdown rows; each
`bench.rs` says what it builds and times.

```bash
cargo test -p artidir-core --release -- --ignored --nocapture --test-threads=1 store::bench
```

**W and L** run from the Mac app's repository, by its measuring script and
its smoke script. Both write the same workspace of 1,118 files (9.1 MB)
into a scratch folder: 1,000 entries of notes, logs, and JSON, a fifth of
the notes in Arabic, and 12 apps beside a single-file app of 500 KB. L's
clock starts just before the system is asked to open the link, and the
window and the save are polled every 5 ms.

**U** keeps no script. Start a release build's `artidir core --stdio` with
`--source main=<workspace>` and `--state <an empty folder>`, and time each
request from its line written to its reply read; every call only reads. The
rows after a change used a workspace made for them, of 20 apps with 120
files each in twelve folders of `data/runs/`, and 20 agent cards that each
fill one: 20 times, write one new file, wait 600 ms, and time the request.
Base64 was timed in a program of its own.
