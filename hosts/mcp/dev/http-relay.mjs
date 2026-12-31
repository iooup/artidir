// A development relay for MCP Apps hosts that run in a browser, such as the
// ext-apps basic-host, which `artidir mcp --http` refuses by design (no CORS
// allowance, a bearer token): it serves Streamable HTTP on 127.0.0.1 and
// relays each JSON-RPC message to an `artidir mcp --stdio` child. Not
// shipped. One child per client that initializes
// (its Mcp-Session-Id names it), one shared child for stateless clients.
// It answers every request with JSON, never an event stream, and accepts
// browser requests from one origin only (RELAY_ORIGIN, by default the
// basic-host's http://localhost:8080). Zero dependencies.
//
//   node hosts/mcp/dev/http-relay.mjs 3001 -- artidir mcp --stdio --app main:apps/tasks
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { createServer } from "node:http";
import { createInterface } from "node:readline";

const [port, dash, command, ...args] = process.argv.slice(2);
if (!/^\d+$/.test(port || "") || dash !== "--" || !command) {
  console.error("usage: node http-relay.mjs <port> -- <command> [args...]");
  process.exit(2);
}
const origin = process.env.RELAY_ORIGIN || "http://localhost:8080";
const sessions = new Map();

function child() {
  const proc = spawn(command, args, { stdio: ["pipe", "pipe", "inherit"] });
  const waiting = new Map();
  createInterface({ input: proc.stdout }).on("line", (line) => {
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      return;
    }
    const resolve = waiting.get(JSON.stringify(message.id));
    if (resolve) {
      waiting.delete(JSON.stringify(message.id));
      resolve(message);
    }
  });
  proc.on("exit", (code) => console.error(`relay: a child exited with ${code}`));
  return {
    proc,
    send(message) {
      proc.stdin.write(JSON.stringify(message) + "\n");
      if (message.method === undefined || message.id === undefined) return null;
      return new Promise((resolve) => waiting.set(JSON.stringify(message.id), resolve));
    },
  };
}

const headers = {
  "access-control-allow-origin": origin,
  "access-control-allow-headers": "content-type, accept, mcp-session-id, mcp-protocol-version, last-event-id",
  "access-control-expose-headers": "mcp-session-id",
  "access-control-allow-methods": "POST, GET, DELETE, OPTIONS",
  vary: "origin",
};

createServer(async (req, res) => {
  if (req.headers.origin !== undefined && req.headers.origin !== origin) {
    res.writeHead(403).end();
    return;
  }
  if (req.method === "OPTIONS") {
    res.writeHead(204, headers).end();
    return;
  }
  const id = req.headers["mcp-session-id"];
  if (req.method === "DELETE") {
    sessions.get(id)?.proc.kill();
    sessions.delete(id);
    res.writeHead(200, headers).end();
    return;
  }
  if (req.method !== "POST") {
    res.writeHead(405, headers).end();
    return;
  }
  let body = "";
  for await (const chunk of req) body += chunk;
  let message;
  try {
    message = JSON.parse(body);
  } catch {
    res.writeHead(400, headers).end();
    return;
  }
  const out = { ...headers };
  let session;
  if (message.method === "initialize") {
    const fresh = randomUUID();
    session = child();
    sessions.set(fresh, session);
    out["mcp-session-id"] = fresh;
  } else if (id !== undefined) {
    session = sessions.get(id);
    if (!session) {
      res.writeHead(404, headers).end();
      return;
    }
  } else {
    if (!sessions.has("")) sessions.set("", child());
    session = sessions.get("");
  }
  const reply = session.send(message);
  if (reply === null) {
    res.writeHead(202, out).end();
    return;
  }
  const answer = await reply;
  res.writeHead(200, { ...out, "content-type": "application/json" }).end(JSON.stringify(answer));
}).listen(Number(port), "127.0.0.1", () => {
  console.error(`relay: http://127.0.0.1:${port}/mcp -> ${command} ${args.join(" ")}`);
});
