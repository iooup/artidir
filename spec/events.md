# Events

This file owns watching and invalidation. Events are invalidations
(invariant I6): they tell a consumer to re-read; they are never a source of
truth.

## 1. What is watched

Subscriptions cover only what someone is looking at; on macOS they are
served from one recursive stream per source:

| Subscription | Watches | Typical subscriber |
|---|---|---|
| `{ refs: [Ref] }` | Exact files | An open Markdown document; an app's entry |
| `{ dir: Ref }` | One directory, non-recursive | The apps rail (`main:apps`); a folder grid currently on screen; each folder of an open app's `data/` tree (bounded by `DataMaxDepth` and `WatchMaxPaths`) |

- Consumers subscribe only to exact files and single directories; no
  consumer receives a whole-tree subscription.
- **One stream per source on macOS.** The core keeps one recursive FSEvents
  stream per available source and serves every subscription from it:
  subscriptions filter its events, so FSEvents costs no descriptor per path.
  The same stream tells the search index which folders changed, and the
  next request that needs the index looks at those again, or at the whole
  source where the stream lost events, so `catalog.search` and the
  MCP host's view of visible apps stay fresh without polling
  ([decision 22](../docs/decisions.md#22-rust)). On Linux, where a
  recursive watch costs one inotify watch per directory, each subscription
  watches its own directory, and the search index is a snapshot that the
  next `catalog.search` rebuilds once it is older than
  `SearchSnapshotMaxAgeSecs`.
- **A kqueue of the core's own on iOS**, which has no FSEvents, and where
  the core runs in the iOS app: a vnode for each folder a
  subscription watches, and one for each file in such a folder while the
  vnodes hold at most half the descriptors the process may open. kqueue
  says that a folder's entries changed, never which, so the core lists the
  folder again and compares it with what it last saw there: an entry added,
  removed, or whose identity, size, or date changed, or whose bytes came to
  or left this device, is what changed (a folder's own date, which moves
  with what is inside it, is not compared).
  A write in place to a file without a vnode changes no folder; it shows
  when a subscription asks for its folder again (§5). A watched folder that
  is deleted, moved, or revoked is reported itself, and what its rel names
  then, if anything, is watched in its place. As on Linux, the search index
  is a snapshot.
- The total of active subscription paths is capped by `WatchMaxPaths`.
- Implementation: the `notify` crate (FSEvents on macOS, inotify on Linux),
  and `core/fsroot/watcher` on iOS. An exact-file subscription also sees its
  parent directory, so that atomic replacement by rename is observed.
- An exact-file subscription may name a file that does not exist yet; its
  folder must. A symlink inside the root is followed, and invalidations name
  what the subscription named.
- Events that change nothing a reader sees — opening, reading, metadata
  — and the core's own staging names (`.artidir-tmp-*`) are not reported.
  Metadata is a path's mode, owner, extended attributes, and when it was
  last read. Where a path is judged by its event's kind — on Linux, and on
  macOS where the next item says — a change of its date alone is metadata
  too; where it is judged by what it holds — on iOS, and on macOS for a
  watched path — it is a change, since a listing shows it.
- **On macOS a watched path is judged by what it holds, not by its
  event.** FSEvents tells a path with the flags its earlier changes
  gathered: a file made moments before is told as created and written
  again when only its metadata changes. So a path an event names in a
  folder a subscription watches is compared with what was last seen
  there, as on iOS: whether an entry is there, its identity, and, for a
  file, its size, its date, and whether its bytes are on this device.
  What was last seen is what the folder held when its first subscription
  began or when events were lost, or what the path held when it was last
  reported; a later subscription to the folder changes none of it. Only
  a difference is reported. A path not there when last seen and not
  there now is judged by its event's kind: a lock file or an atomic
  save's temporary file may come and go between two looks, and be listed
  between. A watched folder's own path is judged by its event's kind,
  since a folder moved away and back may hold what changed while it was
  away; it is reported whatever its event when another folder, or none,
  is at its rel, and what that one holds is then judged by its events'
  kinds until the core lists the folder again. A path no watched folder
  holds, one that cannot be looked at, and one past the entries the core
  keeps, of a large folder or of a source's watched folders in all, are
  judged by the event's kind, as on Linux. A date of a whole second, as
  volumes that keep dates to the second write it, is not taken as
  unchanged until it was seen two seconds later. Three misses are
  accepted. On exFAT, which keeps dates in ticks of 10 ms, a rewrite of
  the same size in the same tick as the write before a look is not seen.
  A rewrite in place that keeps a file's identity and size and puts its
  date back, as `rsync -c --inplace -t` and
  `exiftool -P -overwrite_original_in_place` can, is not seen, on macOS
  as on iOS. A file moved away and back between two looks, keeping its
  identity, size, and date, is not told again where it came back, on
  macOS as on iOS, whether it was renamed, moved out of its folder and
  in again, or unlinked and linked again from another of its names: on
  macOS a rename an atomic save made just before carries the same flags
  and leaves the same stamp, and on iOS the kqueue compares two
  listings, between which a file made and gone is not seen either.
- **On macOS a database is looked at too.** FSEvents tells a write once
  the program that made it closes the file, and one that fills a database
  may keep it open for days. So while a guest that may query a database
  subscribes to it, the core looks at it, and at its log, every
  `QueryChangedMinMs`, and reports a difference as it does one an event
  names. Any other file held open is reported when it is closed.
- On macOS a source's stream starts with its first subscription or its
  first search. A source's watcher runs while the source is in the table
  and available: a change of the table keeps the watcher of each source
  whose folder is unchanged, and the watcher of a source that left the
  table, whose folder changed, or that is listed overlapping another or
  machine state
  ([`refs-and-storage.md` §1](refs-and-storage.md#1-sources)), stops with
  the last subscription that uses it.

## 2. Coalescing and generations

- Raw events are coalesced per subscription for `WatchCoalesceMs`.
- A window opens at the first event a subscription covers and closes
  `WatchCoalesceMs` later with one `watch.invalidated` — or, when it names
  a path the core is still writing, once that write ends (§3). An event
  before it is sent joins it; an event after it opens the next window.
- How many windows one change opens is the system's timing, not the
  change's. Under load FSEvents may report the parts of one write more
  than `WatchCoalesceMs` apart — a new file's creation, then its data —
  and may show a stream what changed under its path shortly before it
  started, late and merged with the next change at the same path. Each
  part that finds a path a subscription covers changed since it was last
  seen (§1) opens a window of its own, which costs its consumer one more
  read (invariant I6).
- `refs` names what changed, as the subscription named it: its files, or a
  folder's entries that changed and the folder itself when it changed. Past
  256, a folder's invalidation names the folder alone.
- A watcher that lost events or failed invalidates everything its
  subscriptions cover, with `rescan` (§5).
- Each emitted `watch.invalidated` increments the subscription's generation.
  Generations are strictly increasing; a consumer that sees a gap re-reads
  everything it holds for that subscription.
- `reason` is `external` for changes the core did not make, `self` for its own
  writes (§3), and `rescan` after watcher recovery.

## 3. Self-write echo

Before a write's change is made — under the lock of the target's folder,
right before the rename or the unlink — the store records
`{resolvedPath, revision, writer}`: the revision the write will leave. The
write settles the record once it has succeeded, and withdraws it when it
fails or is stopped, before or after its change. A subscription's window
that closes while it names a path with a write under way waits until that
write is settled or withdrawn. Then each path it names that the core wrote
is read: if the digest equals the revision of the last write there that
succeeded, the event is delivered with `reason: "self"` to other
subscribers and suppressed for that write's writer. If it differs, it is
`external`.

- The writer is the principal that made the write; a delete records the
  path's absence.
- **What `self` guarantees.** `self`, and silence for the writer, say that
  once the core's writes to the path had ended, the path held exactly what
  the last of them that succeeded left there. A window that closes before
  a write is answered never hears that write's change as `external`, so
  long as the write ends within `WatchSelfWaitMs` of the window's close.
- **What stays `external`.** A path that holds anything else once the
  core's writes to it have ended, whoever changed it and whenever: before
  a write's change, between its change and its answer, or after it. A
  write that fails or is stopped counts for nothing: the path is judged
  against the last write that succeeded, as if the failed one had not
  been tried, so a change it made is `external` unless it left that
  write's bytes.
- **What is `self` though someone else changed it.** A path that holds
  exactly what the core's last success left: someone else's change that
  the core's own change then overwrites, and someone else's change and
  change back, within one window, to those bytes or that absence. The
  bytes are the same, and there is nothing to re-read.
- A window waits for the core's writes at most `WatchSelfWaitMs` past its
  close, however many follow one another; a path still being written then
  is `external`. A window that names no path being written does not wait.
  A window that waits gathers every change it covers meanwhile, and is
  judged as one.
- A write that succeeded is recorded for `WatchSelfRecordMs` from then,
  while the core watches that source — for a subscription, or on macOS
  for its search index — and is dropped once the path holds other bytes
  than it left.
- A window whose changes are all the writer's own sends it nothing and
  takes no generation; a window that mixes the core's own changes with
  others is `external`.

## 4. Consumers

- **Every consumer** subscribes first and then reads what it watches: a
  change made before the subscription brings no event, and one made just as
  a stream starts may bring none.
- **Bridge host:** watches, as the guest's own instance, its app folder and
  each folder of its `data/` tree down to `DataMaxDepth`, taking up a new
  folder when it appears, until `WatchMaxPaths` refuses more. For a change
  under `data/`, send a clean guest `notifications/artidir/changed` with
  `{ file, revision }` or `{ dir }` (it re-reads or re-lists); send a dirty
  guest `notifications/artidir/stale` with the same and let the shell show
  "changed on disk" with Reload and Keep Mine
  ([`bridge.md` §5](bridge.md#5-artidir-extensions)). Keep Mine only hides the
  bar: the guest's next save of that file meets `conflict`. A gap in
  generations is a change to the whole folder. A guest of the past holds
  no `watch`, and is sent no change
  ([`bridge.md` §9](bridge.md#9-a-guest-of-the-past)).
- **Shell folder views:** re-list from a fresh `catalog.list`; never patch the
  list from the event alone.
- **Apps rail:** a directory subscription on `main:apps`, and an exact-file
  subscription on each shown app's `arti.json`, one per source, since an
  app renamed or given another icon or accent in its manifest changes
  nothing in `main:apps` itself; each invalidation re-reads `catalog.apps`.
  A window that shows a tile's line
  ([`format.md` §3.4](format.md#34-the-tile)) also subscribes to the file
  each app's `tile.ref` names, for the same reason: a change inside an
  app's `data/` changes nothing in `main:apps`. The file may not exist
  yet, but its folder must (§1): while an app has no `data/`, the window
  watches the app's folder, as a directory, until `data/` appears there.
- **What waits:** a window that shows `catalog.waiting`
  ([`api.md` §3](api.md#3-methods)) keeps it current as it keeps a tile's
  line: with the apps rail's subscriptions, an exact-file subscription on
  each waiting file and receipts file the call gave, and a directory one
  on each outbox, since a change inside an app's `data/` changes nothing
  in `main:apps`; each invalidation re-reads `catalog.waiting`. A file may
  not exist yet, but its folder must (§1): while a folder is absent, the
  window watches the nearest folder that holds it, as a directory, until
  it appears. Its own `waiting.answer` and `waiting.prune` are silent for
  it (§3), so it re-reads after each. It calls `waiting.prune` for each app
  that names an outbox and says `mayAnswer`: when it starts reading the
  list, when that app's receipts change, and when a list shows a settled
  answer. One call at a time for an app; a refusal shows nothing.
- **What agents propose:** a window that shows `proposals.list`
  ([`refs-and-storage.md` §10](refs-and-storage.md#10-proposals)) re-reads
  it after its own `proposals.accept` and `proposals.reject`, which are
  silent for it (§3); on each invalidation of a file a listed proposal
  names, an exact-file subscription each, since a change there may make
  it stale; and each minute while artidir runs, since an agent's host
  keeps a proposal in machine state, which no watch reaches.
- **Agents section:** a directory subscription on `main:agents` — on the
  workspace's root while that folder is absent, so the first card is seen —
  and, for what the cards fill, a directory subscription on each folder and
  an exact-file one on the files of each source, each card's own
  `arti.json` among them, since a card changed in its folder changes
  nothing in `main:agents` itself; each invalidation re-reads
  `catalog.agents`, as does each minute while artidir runs, since late is a
  state time alone brings and the Dock icon counts the agents that need the
  user
  ([decision 33](../docs/decisions.md#33-agents-and-their-cards)).
- **Markdown editor:** clean → reload; dirty → same bar as guests.
- **Entry file of an open guest:** a change to the entry HTML reloads a clean
  guest (the "save → see" loop for authors) and offers Reload on a dirty one,
  which reloads by itself once it reports clean. A change to an app's
  `arti.json` does the same, since the contract is derived again
  ([`capabilities.md` §5](capabilities.md#5-consent-revocation-and-contract-changes)).
  A standalone page's instance may not watch, so the shell watches the page
  file.

## 5. Health

`watch.health` reports `running`, `degraded` (some subscriptions failed), or
`failed`. Recovery restarts the watcher at most `WatchRecoveryAttempts` times;
after that, health stays `failed` and visible, and the shell offers manual
refresh. The next successful mount or explicit refresh tries again. There is
no unbounded retry loop.

- A source's watcher that fails is started again at once, and each of its
  subscriptions gets a `rescan`. Restarts count per source since it was
  last asked for; when they run out the source is not watched.
- Health looks at the sources that have subscriptions: `failed` when none
  of them is watched, `degraded` when one is not or a subscription's folder
  could not be watched again after a restart, `running` otherwise. It is
  sent when it changes; `detail` names source ids, never paths.
- An explicit refresh is a new subscription on that source — the shell's
  manual refresh subscribes again. It starts the watcher once more with its
  restarts counted afresh, and the source's other subscriptions get a
  `rescan`. On iOS a new subscription on a folder already watched also lists
  it again, and what changed since it was last listed is reported to every
  subscription that covers it (§1).
