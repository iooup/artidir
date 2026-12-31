# hosts/mcp

`artidir mcp`: workspace files and apps over the Model Context Protocol.
Contract: [`spec/mcp.md`](../../spec/mcp.md). Decision:
[12. The MCP host](../../docs/decisions.md#12-the-mcp-host).

## Local use

```jsonc
// Claude Desktop / Claude Code MCP config (stdio). Grants come from the
// desktop app's Settings › Agents — agents read nothing until you show it —
// and the app can also write this entry for you.
{ "mcpServers": { "artidir": { "command": "artidir", "args": ["mcp", "--stdio"] } } }

// Without the desktop app (Linux, CI): grants as flags.
{ "mcpServers": { "artidir": { "command": "artidir",
  "args": ["mcp", "--stdio", "--read", "main:notes",
           "--app", "main:apps/tasks", "--allow-write", "main:apps/tasks"] } } }
```

A client that adds a server by command takes the same arguments:

```sh
claude mcp add --scope user artidir -- artidir mcp --stdio   # Claude Code, in every project
pi mcp add artidir -- artidir mcp --stdio                    # Pi
```

A client that loads tools on demand, as Pi does by default, shows the model
the first line of the server's instructions
([`spec/mcp.md` §3.2](../../spec/mcp.md#32-instructions)) in place of the
tools until it needs them.

Without a grant flag the grants are the desktop app's Settings › Agents
(`agents.json` in machine state), read again whenever the file changes, so
a switch applies to the agent's next call; any grant flag replaces the file
for that client. When the tools change — an app's manifest becomes valid or
invalid, an app is shown or hidden, a grant adds a tool — the host sends
`notifications/tools/list_changed` on a client's `subscriptions/listen`
stream, or to a session that initialized.

### Over HTTP

For a client that speaks Streamable HTTP and can send a header, the host
listens on a loopback address — an IP address, never a name — and answers
at `/mcp`, statelessly, only to requests that carry the token its file
holds ([`spec/mcp.md` §1](../../spec/mcp.md#1-transports)):

```bash
artidir mcp --http 127.0.0.1:7788 --token-file ~/.config/artidir/mcp.token
# artidir mcp: made a new token in …/.config/artidir/mcp.token   (the first time)
# artidir mcp: serving http://127.0.0.1:7788/mcp
```

The first run makes the file, readable by you alone; a later run refuses one
that others may read. Every request carries
`Authorization: Bearer <the token>`; what else is checked before a request is
read is in [`spec/mcp.md` §1](../../spec/mcp.md#1-transports). To try it
without putting the token in the process list:

```bash
printf 'Authorization: Bearer %s\n' "$(cat ~/.config/artidir/mcp.token)" |
  curl -s -H @- -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -H 'MCP-Protocol-Version: 2025-11-25' \
    -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' \
    http://127.0.0.1:7788/mcp
```

A web page cannot call it: no response carries a CORS allowance.

What each tool takes, returns, and needs, and which tools a client sees under
which grants, is in [`spec/mcp.md` §3](../../spec/mcp.md#3-tools).

## Checking an app in the ext-apps basic-host

The `basic-host` of
[ext-apps](https://github.com/modelcontextprotocol/ext-apps) is the
reference MCP Apps host. It reaches servers over Streamable HTTP from the
browser, which `artidir mcp --http` refuses by design — it sends no CORS
allowance, so a page's request never gets through — and so a development
relay serves it instead. The relay listens on 127.0.0.1, spawns one
`artidir mcp --stdio` per client session, and accepts browser requests only
from `RELAY_ORIGIN` (default `http://localhost:8080`).

```bash
cargo build -p artidir
cp -R examples /tmp/artidir-ws && mkdir -p /tmp/artidir-state
ARTIDIR_WORKSPACE=/tmp/artidir-ws ARTIDIR_STATE_DIR=/tmp/artidir-state \
  node hosts/mcp/dev/http-relay.mjs 3001 -- target/debug/artidir mcp --stdio \
  --app main:apps/tasks --allow-write main:apps/tasks
# In a clone of ext-apps at tag v2.0.0, in examples/basic-host (needs bun):
npm install && NODE_ENV=development INPUT=index.html npx vite build \
  && NODE_ENV=development INPUT=sandbox.html npx vite build \
  && SERVERS='["http://localhost:3001/mcp"]' bun serve.ts
```

Open `http://localhost:8080`, pick `app_main_tasks`, and call it. The view
is the tasks example a workspace is seeded with (`examples/apps/tasks`, the
one the manual checks use): it reads `data/board.json`, and a task added, ticked, or
moved saves with `arti_save`, the file keeping its key order. To see a
view's error reach `arti_log`, put the page of this host's tests in its place
(`cp hosts/mcp/testdata/workspace/apps/tasks/app.html /tmp/artidir-ws/apps/tasks/`)
and press its Throw an error; `artidir logs main:apps/tasks` with the same two
variables shows it.

## Optional remote pattern (documented, not built)

**artidir ships none of this.** The MCP host never listens beyond loopback,
and nothing in artidir opens a tunnel, runs a proxy, signs anyone in, or keeps
the server running. A user who wants to reach their workspace from
elsewhere — Claude on a phone, say, or ChatGPT, which reaches servers only
at a public HTTPS address, as OpenAI documents it — can put their own
infrastructure in front of [`--http`](#over-http). What follows is what that
infrastructure must do; no check of artidir's covers it.

```text
client (a phone's MCP connector, or an MCP server portal)
  │  HTTPS to a public hostname
  ▼
access proxy ── authenticates the person on every request, then adds the token
  │
  ▼
tunnel ─────── an outbound connection from the Mac; sets the loopback Host
  │
  ▼
artidir mcp --http 127.0.0.1:7788 ── the loopback gate: Host, Origin, token
```

### What each layer must do

- **The tunnel** runs on the Mac and connects out, so no port is opened to
  the network. It forwards only `/mcp` to `http://127.0.0.1:7788` and
  presents the loopback `Host` — `127.0.0.1:7788` or `localhost:7788` — to
  artidir: the gate answers `403` to any other `Host`, the public hostname
  included, because that is what DNS rebinding looks like. Where the tunnel
  can check the access proxy's signed assertion itself, it should, so a
  request that did not pass the proxy is refused before it reaches the
  Mac's loopback.
- **The access proxy** authenticates the person on every request and admits
  only the owner; the public hostname is never open. MCP clients that call
  from a server send no `Origin`. Leave the header alone: a request that
  carries one comes from a browser, and the gate refuses it (`403`) on
  purpose.
- **The token** stays in its file on the Mac, readable by the owner alone
  ([`spec/mcp.md` §1](../../spec/mcp.md#1-transports)). A phone's connector
  signs in to the proxy, not to artidir, so the proxy adds
  `Authorization: Bearer <the token>` to the requests it has admitted, and
  keeps the token as a secret setting; a client that can send its own
  headers may carry it instead. Never put it in a URL. To replace it, stop
  `artidir mcp --http`, delete the file, start it again (it makes a new
  token), and give the new one to the proxy.
- **An MCP server portal**, if one is used, is the endpoint the client
  adds. It signs the person in with the same policy and forwards to the
  tunnel's hostname at `/mcp`; everything above still applies to what
  reaches the Mac.

### What an agent reached this way sees

Exactly what **Settings › Agents** grants on the Mac, read again whenever
it changes, so a switch turned off there applies to the next remote call.
Nothing is readable by default
([`spec/mcp.md` §2](../../spec/mcp.md#2-grants)). Started with grant flags,
the process gives those flags instead and ignores the settings; that is one
way to show a remote agent less than local ones. Every client of one
`artidir mcp --http` process shares one principal and its grants, and an app
one of them creates joins those grants. Views rendered by a remote MCP Apps
host have no network, as anywhere outside the desktop app.

### What stays on the Mac

The workspace, its history, the diagnostics, and the Agents settings stay on
the Mac, but for what a client reads or writes through the tools: that
crosses the proxy and the tunnel, and a provider that ends TLS at its edge
can see it. The token leaves the Mac only as the proxy's secret setting. The
Mac must be awake with `artidir mcp --http` running; when it sleeps or goes
offline, nothing answers.
