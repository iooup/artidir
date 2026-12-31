# keys

`artidir-keys`: keeps the keys the user named, each bound to one host,
in the system's own keychain, and sends one request to that host with
the key in it. Decision:
[53. Keys](../docs/decisions.md#53-keys).
This file owns its commands.

It is a program of its own. It links no crate of this workspace but
`artidir-base`, the code the core shares that grants nothing
([decision 56](../docs/decisions.md#56-shared-crates)),
no program of the workspace links it, and none starts it (`cargo xtask
check` holds all three). It links no network code: it starts the
system's `curl` for a request, and the system's own tool for the
keychain, each by its absolute path. It has no daemon and no socket:
each call is one process that ends. It writes nothing in a workspace.
The core, the `artidir` binary, and the companion never start it; an
agent's script calls it, and the desktop host does, for a page's call and
to list the user's keys.

`cargo xtask check` also reads its sources, its tests left out. It fails on a
feature, a build script, or unsafe code, and on a variable, a started
program, a `cfg`, or a public name past those `xtask/src/check.rs` lists
(`check_keys_sources`). That is a tripwire, not a proof, and a reader of each
change holds the rest. It reads no function's body, so a `Context::path` that
took a program's path from a file, which `send` then starts, would pass. It
reads no string's text, so a path such as `/proc/self/environ` would too.

## Commands

| Command | Does |
|---|---|
| `artidir-keys add <name> --host <host> [--header '<Name>: <prefix>{}<suffix>'] [--allow-header <name>]...` | Names a key and binds it to one host. `artidir-keys` asks for the key at the terminal without echo, twice, gives it to the store, and reads it back; one not kept whole is taken out again. It says which store keeps it, and who else can read it there. |
| `artidir-keys list [--json]` | The names, hosts, header forms, the headers a caller may set, and stores. Never a key. |
| `artidir-keys remove <name>` | Takes the key out of its store and the binding away. |
| `artidir-keys send <name> <method> <path> [--host <host>] [--for <ref>] [--header '<Name>: <value>']... [--json] < body` | Sends one request to the bound host with the key in its bound header, and prints the answer's body. |
| `artidir-keys log [--json]` | The uses, oldest first. |
| `artidir-keys version` | Its version. |

Every command but `version` refuses to run as root, in words, before it
reads anything: the keys are a user's own. Every command first sets the
core file limit to 0, soft and hard, for itself and for each program it
starts, so a crash of any of them writes no core file. A Linux system
that pipes cores to a handler (a `core_pattern` that begins with `|`)
is not held to that limit by the kernel, only by the handler:
`systemd-coredump` processes a core only when the limit allows one, and
another handler may keep it.

Text it shows from elsewhere (a store's or `curl`'s words, a name or an
argument it refuses, a path) is cut to a bound, the `…` that marks a
cut counted in it, and then each character the rule that shows text
writes out is written as an escape, as `artidir` writes one: a line
break as `\n`, another as `\u{202e}`. The rule is the core's, from
`artidir-base`
([decision 56](../docs/decisions.md#56-shared-crates)),
so such text cannot drive the terminal or forge a line.

| Exit | Means |
|---|---|
| 0 | Done; for `send`, the service answered 2xx. |
| 1 | Refused, and said why: nothing was sent, or the answer held the key. |
| 2 | A usage error. |
| 3 | It could not: a store, a file, or `curl` failed, or the answer or its time passed a bound. |
| 4 | `send`: the service answered, with a status that is not 2xx. The body is printed as for 2xx. |

For `send`, the code `--json` gives says whether a request may have
reached the service, which a caller needs before it sends one again:

| Code | Exit | May have reached the service |
|---|---|---|
| `usage` (a path or a method too), `root`, `no_key`, `binding_invalid`, `bindings_invalid`, `host_differs`, `header_refused`, `body_too_large`, `request_too_large`, `body_timed_out`, `body_unreadable`, and each `folder_…` and `file_…` | 1, 2, 3 | No |
| `no_key_in_store`, `store_gave_nothing`, `store_failed`, `key_invalid`, `log_failed`, `curl_not_started` | 3 | No |
| `unreachable`, `tls_failed` | 3 | No: no request was made over the connection |
| `answer_held_key` | 1 | Yes, and it answered |
| `too_large` | 3 | Yes, and it answered |
| `timed_out`, `curl_failed` | 3 | It may have: `curl` started |

### `add`

- **The name** has the grammar of an outbox file's id
  ([`spec/format.md` §3.5](../spec/format.md#35-the-outbox-its-receipts-and-what-waits)): `^[a-z0-9][a-z0-9-]{0,63}$`.
  A name is bound once; `remove` it first to bind it again.
- **The host** is written as a manifest's `network` writes one
  ([`spec/format.md` §4](../spec/format.md#4-network)): lowercase labels, no
  scheme, port, path, or wildcard.
- **The header's form** is `Authorization: Bearer {}` unless `--header`
  names another, with `{}` once where the key goes. Its name is never
  one that frames the request or says where it goes (`Host`,
  `Content-Length`, `Transfer-Encoding`, `Connection`, `Keep-Alive`,
  `Upgrade`, `TE`, `Trailer`, `Expect`, `Forwarded`, `Proxy-*`,
  `X-Forwarded-*`), nor `Content-Type` or `Accept`, which a caller sets.
- **`--allow-header`** names a header a caller of `send` may set beside
  `Content-Type` and `Accept`: at most 16, each once, never the bound
  header or one of those above, and never `Accept-Encoding`,
  `Accept-Charset`, `Range`, or `If-Range`, which change how an answer
  is encoded or cut, so a key the service echoed would not be found in
  it.
- **The value is never an argument, never in the environment, and never
  from a pipe**: `add` refuses unless its standard input is a terminal.
  `artidir-keys` asks for it there itself, for every store, twice, and
  reads it byte by byte with the terminal out of its line mode, so no
  line limit of the terminal's cuts it. Echo goes off once, before the
  first question, and comes back once, after the second answer or as
  `add` gives up: nothing typed or pasted between the two is shown, and
  a key pasted twice answers both. Both answers are read before either
  is judged, and an empty line answers nothing, so the line feed of a
  pasted line's CR LF is not taken for one. What was typed before the
  first question is dropped as echo goes off, and what is typed after
  the second answer's return is dropped as it comes back, so no part of
  a key goes on to the shell. A signal that ends `add` while it asks leaves
  the echo off, and `stty sane` brings it back. A key is 1 to
  8,192 visible ASCII characters with no space, and a store may take
  fewer (below).
- **The store** is chosen here, once, and named in the binding; `send`
  asks that store and no other.
  - On a Mac, the Keychain. `/usr/bin/security -i` is given one command
    on its standard input, `add-generic-password -s "artidir-keys" -a
    "<name>@<host>" -l "artidir-keys: <name> for <host>" -U -w "<key>"`,
    each value in double quotes with each `"` and `\` after a backslash,
    as its interactive mode reads them. The key is never one of its
    arguments: asked with `-w` and no value, `security` reads one with
    `getpass(3)`, which keeps 128 characters and drops the rest.
  - On Linux, the Secret Service, when it answers:
    `/usr/bin/secret-tool lookup service artidir-keys account artidir-keys-probe`
    exits 0, or exits 1 and says nothing. Then `secret-tool store
    --label=… service artidir-keys account <name>@<host>` is given the
    key alone on its standard input, with no newline after it, since it
    keeps every byte it reads there.
  - With neither — no tool at that path, or a Service that answers with
    an error — the keys file: `artidir-keys` keeps `<name>@<host> <key>`
    in `keys` in its folder. `add` names the file, says that any program
    running as the user can read it, and says why no keychain answered.
- **A key is kept whole or not at all.** After a keychain's tool keeps
  it, `add` reads it back as `send` would and compares it with the one
  typed. A key that differs (`key_not_kept_whole`), that the store
  cannot give back (`key_not_checked`), or that a tool which then
  failed may have kept (`store_failed`, with the words it gave before
  `security -i`'s own `…: returned <n>`), is taken out and nothing is
  bound; when taking it out fails too, `add` says so and gives the
  command that takes it out by hand. On a Mac with more than one
  keychain in its search list, the read-back, like `send`, reads the
  first item of that name: one an earlier keychain holds is the one
  `send` would use, so `add` refuses, takes that one out, and leaves the
  new key in the default keychain unbound, where a second `add` binds
  it.
- **The longest key each store takes**, refused before its tool is
  started (`key_too_long`), with words that give the room left:

  | Store | Longest key | Why |
  |---|---|---|
  | The keys file | 8,192 characters | the program's own bound |
  | The Keychain | 4,015 − 2 × (the name's length + the host's), each `"` or `\` counted twice: 3,977 for `mail` at `api.example.com`, and at least 3,381 for any name and host | `security -i` reads its standard input 4,095 bytes at a time and runs what is past them as a command of its own, so the line `add` writes is at most 4,094 bytes before its newline |
  | The Secret Service | 8,191 characters | `secret-tool` reads at most 8,192 bytes of its standard input and calls a key of that many too long |
- **A key is kept under its name and its host together**:
  `<name>@<host>` is the Keychain item's account and the Secret Service
  item's `account`, under the service `artidir-keys`, and the line of the
  keys file. A bindings file that was changed, or found through another
  `HOME`, can only name a key for the host it was bound to.
- **Who else can read a key.** A script that calls `artidir-keys` is
  never handed the key, and needs none. A program that goes to the store
  itself can read it: on a Mac any program running as the user, with no
  prompt, by `/usr/bin/security find-generic-password -s artidir-keys -a
  <name>@<host> -w`, since the item trusts `security`, which any program
  can run; in the Secret Service any program of the session while the
  keyring is unlocked; in the keys file any program running as the user.
  `add` says so of the store it chose. What would close this on a Mac is
  the program itself as the item's one trusted reader, which needs the
  system's Security framework and a signed binary. It is not built.

### `send`

- **The request goes to `https://<the bound host><path>` and nowhere
  else.** `method` is `GET`, `POST`, `PUT`, `PATCH`, or `DELETE`, as
  written.
- **The path** is refused, before any store is asked, unless it begins
  with one `/` (never `//`), holds only what a URI's path and query may
  (letters, digits, `-._~!$&'()*+,;=:@/?`, and `%` with two hex digits),
  and is at most 8,192 bytes. So no fragment, backslash, space, line
  break, other control character, non-ASCII character, brace, or
  bracket, and no segment before the query that is `.` or `..` with
  each dot written as `.`, `%2e`, or `%2E`. A server may still read
  other spellings as a dot segment (`..;`, `%252e`): that reaches no
  host but the bound one, which any path may already reach. `curl` sends the path as it is (`--path-as-is`,
  `--globoff`), so it reaches the bound host and the log records what
  was sent.
- **`--host`**: the host the caller expects. When the binding names
  another, nothing is sent (`host_differs`). A script may leave it out;
  the desktop host always gives it.
- **`--for`**: who the call is for, as declared — an app's Ref from the
  desktop host. Text of at most 256 bytes with no control character. It
  is logged and grants nothing; so are `ARTIDIR_BY` and `ARTIDIR_RUN`,
  which a run sets, recorded when they are such text.
- **`--header`**: `Content-Type`, `Accept`, and the headers the binding
  allows, matched in any case, each once, at most 32; a value is visible
  ASCII and spaces, at most 1,024 bytes. The bound header is refused in
  any case (`header_refused`), and so is any other.
- **The body** is standard input, read to its end, unless standard
  input is a terminal: any bytes, at most `KeysRequestMaxBytes`, and
  within `KeysSendMaxSeconds`. It is sent with whichever method it
  comes, `GET` and `DELETE` too; `POST`, `PUT`, and `PATCH` send one, empty if none came. With
  no `Content-Type` from the caller, none is sent.
- **The key** is read from its store only once the request is checked
  and the body read. A store that does not give a key says what
  happened and sends nothing: a locked or refusing keychain names the
  tool's exit and its words; a missing tool names its path; an item
  the Keychain does not hold says so; a Secret Service that answers
  nothing (it holds none, or its keyring stayed locked, which
  `secret-tool` does not tell apart) says both; an answer that is not a
  key says so.
- **`curl`** is started as `/usr/bin/curl -q --config /dev/fd/<n>`, in
  a process group of its own, with the environment cleared but
  `PATH=/usr/bin:/bin`. `-q` comes first, so it reads no `.curlrc`. Its
  configuration comes on a pipe of its own, descriptor `<n>`, each value
  quoted as `curl` reads a configuration's value: the URL first, then
  `proxy ""`, which keeps `curl` from every proxy, the method, `proto
  =https` and `proto-redir =https`, `max-redirs 0`, `max-time`,
  `max-filesize`, `globoff`, `path-as-is`, the user agent
  `artidir-keys/<version>`, `write-out`, the bound header with the key
  in it, the caller's headers, and, when there is a body, `data-binary
  @-` last. The key's line comes after every line that says where the
  request goes. The body is `curl`'s standard input, which it reads whole at the
  `data-binary` line, so no line of the configuration is longer than a
  header, whatever the body's size. No argument and no variable holds
  the key, the caller's path, a header, or the body.
- **`curl` starts only once all it reads is written.** `curl` reads a
  configuration to its end and runs what it read, so one it read cut
  short could go where its cut sent it. So nothing is written to `curl`
  once it runs:
  - Its configuration is written whole to its pipe, and the pipe's
    writing end closed, before `curl` starts. It is written without
    waiting, so a pipe that holds less refuses it rather than wait for a
    reader. At every bound a configuration is under 64 KiB, which a pipe
    holds on a Mac and, by default, on Linux. A system short of room for
    pipes gives smaller ones; a request whose configuration one does not
    hold is refused (`request_too_large`), and nothing is written to a
    file in the pipe's place: the configuration holds the key.
  - A body a pipe holds goes in one the same way. A larger one goes in a
    file of the program's folder that has no name: made at mode `0600`
    as `.body.` and 16 hex digits, opened a second time to be read,
    without waiting, and its name taken away before a byte of the body
    is written to it. What was opened again must be the file made, and
    the file must have no name left, or the send is refused
    (`file_unwritable`): a network file system that keeps a removed open
    file under a name of its own is refused this way. `curl` is given the
    descriptor that reads it. Its room goes back to
    the system once `curl` and the program have closed it, however
    either ends; its bytes may stay on the disk in blocks the system
    freed, as a removed file's do. A program stopped between making the
    file and taking its name away leaves the name of an empty file,
    which a later `send` takes away once it is a minute old.

  So a program stopped at any point before `curl` starts leaves no
  `curl`, and a `curl` that starts has the whole request, whatever
  becomes of the program after: no cut of what `curl` reads can send the
  key to another host, or send a request other than the whole one. A
  keychain's tool is given its input the same way, in a pipe filled
  before it starts: `add`'s line to `security -i`, and the key to
  `secret-tool`. No option `send` gives `curl` is newer than `curl`
  7.42.0.
- **Bounds**: past `KeysSendMaxSeconds`, or past `KeysResponseMaxBytes`
  of answer, `curl`'s whole group is ended and waited for, and nothing
  of the answer is passed on.
- **The answer**: the body on standard output, as it came; a status that
  is not 2xx says so on the error output and exits 4. A redirect is not
  followed: its status and body are the answer. No header but the
  content type is passed on. **An answer whose body or content type holds
  the key's own text is withheld** (exit 1, `answer_held_key`). The text
  is matched as it is: a key the service echoes in part, or encoded
  another way (escaped, compressed, in another case), is not found, and
  `Accept`, which a caller sets, can ask a service for another form of
  the same answer; so a binding is to a host the user trusts with the
  key. What
  `curl` says of a failure is shown with the key's text taken out first,
  and a line cut by its bound left out.
- **`--json`** writes one line: `{"status": 200, "type": "application/json",
  "body": "…"}`, with `"base64"` in place of `"body"` when the body is
  not UTF-8; or `{"error": {"code": "…", "message": "…"}}`.

The binding read at the start of a `send` is the one it uses to its end.

`curl` runs in a process group of its own, so the bounds can end it
with all it started. A signal that ends `artidir-keys` itself — a
caller's kill, or ^C, which the terminal sends to its foreground group
alone — leaves that `curl` to finish its one request to the bound host
within `KeysSendMaxSeconds`. The log then holds the use's `begun` line
and no other.

### `list --json`

```json
{
  "keys": [{ "name": "mail", "host": "api.example.com", "header": "Authorization: Bearer {}", "allow": [], "store": "keychain" }],
  "unusable": [{ "name": "old", "why": "its host is not a host" }]
}
```

`store` is `keychain`, `secret-service`, or `file`. A binding not as
`artidir-keys` writes one is `unusable`, and `send` refuses it.

### The log

Each `send` that named a bound key writes a line `begun` just before
`curl` starts, and a line of what came of it, the two with the same
`use`; one refused before `curl` writes the second alone:

```json
{"use": "4f1c2a9e0b7d3e65", "at": "2027-01-01T00:00:00Z", "name": "mail", "method": "POST",
 "host": "api.example.com", "path": "/v1/send", "status": 200, "sent": 13, "received": 11,
 "outcome": "done", "why": null, "for": "apps/mail/app.html", "by": "agent:digest", "run": "…"}
```

`path` is without its query. `outcome` is `begun`, then `done`,
`answered` (not 2xx), `withheld`, `too_large`, `timed_out`, or `failed`;
or `refused` alone; with `why` the code. Never a header and never a
body. A use whose `begun` line cannot be written sends nothing
(`log_failed`), so no request goes out unlogged. A line waits at most
five seconds for another use that holds the log. Once the log passes 1 MiB it
is cut to its newest lines: at most 1,000 of them, and at most 512 KiB.
A cut that fails is not a line that failed: the line is written, the
use goes on, and `send` says the log could not be cut, each time, until
it can. A line follows a newline even when the last write stopped part
way, so the part stands on its own line, which `log` leaves out, and the
next line stays whole. `log --json` gives `{"uses": [...]}`.

## Its folder

`~/Library/Application Support/artidir-keys/` on a Mac,
`$XDG_CONFIG_HOME/artidir-keys/` or `~/.config/artidir-keys/` elsewhere,
beside artidir's machine state:

| File | Holds |
|---|---|
| `bindings.json` | The bindings, `{"version": 1, "keys": [...]}`. No part of a key. |
| `keys` | Only where no keychain answered at `add`: one `<name>@<host> <key>` a line. |
| `log` | The uses. |
| `.lock`, `.log.lock` | Held while the bindings, the keys file, or the log change. |

`add` makes the folder at mode `0700` (and on Linux takes away an access
control list it inherited). Each command opens it once, never through a
link, and refuses it in words unless it is the user's own with no group
or other permission and, on Linux, no access control list. Each file in
it is opened relative to that folder, never through a link and without
waiting on a pipe, and refused in words unless it is a plain file, the
user's, with no group or other permission and, on Linux, no access
control list. A file is replaced whole, written at mode `0600` and
renamed over the old; a copy a stopped replace left beside it is
removed at the next. On a Mac no list is read: `add` keeps the keys in
the Keychain there, and reading one takes calls this program does not
make. A keys file on a Mac, with a list that lets others read it, is
there only by the user's own hand.

## Environment

It reads these, once, in `src/main.rs`, and nothing else of the
environment:

| Variable | For |
|---|---|
| `HOME`, and `XDG_CONFIG_HOME` elsewhere than on a Mac | Where its folder is. |
| `ARTIDIR_BY`, `ARTIDIR_RUN` | Who a run says it is, for the log. |
| `DBUS_SESSION_BUS_ADDRESS`, `XDG_RUNTIME_DIR` | Given to `secret-tool`, which finds the session's bus by them. |

No variable names a program it starts, nor its folder but `HOME` and,
elsewhere than on a Mac, `XDG_CONFIG_HOME`.
`security` is given `HOME` and a fixed `PATH`; `curl` only `PATH`.

## Tests

`cargo test -p artidir-keys`. The tests run in a scratch folder, with
stand-ins for `curl`, `security`, and `secret-tool` that record what they
were given; each file of `src/tests/` says at its top what it holds. Only a
test build can put a stand-in in a program's place, type at a terminal, or
send to a loopback address over HTTP, and
[`tests/released.rs`](tests/released.rs) shows the library and the binary
as released have none of these.

The real `curl` runs only against `127.0.0.1` and a name under `localhost`.
No test reaches the network, the user's keychain, a Secret Service, the
user's own folders, or a workspace, so a real TLS request, a real Keychain,
and a real Secret Service are never run by the tests.
