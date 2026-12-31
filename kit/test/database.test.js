// The database layer (spec/rendering.md §2 item 6) over the client, against
// a scripted host: a query goes as `arti_query` for the page's own app, one
// at a time, and a change of a database reaches that database's handlers
// alone.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { build } from "../build.mjs";

const client = readFileSync(new URL("../dist/artidir-client.js", import.meta.url), "utf8");
const layer = readFileSync(new URL("../dist/artidir-database.js", import.meta.url), "utf8");
const tick = () => new Promise((resolve) => setTimeout(resolve, 5));
const plain = (value) => JSON.parse(JSON.stringify(value));
const APP = "main:apps/lab";

/** A page with the client and the layer, over a host that answers each query with `answer`. */
function page({ experimental = { "artidir/live": {}, "artidir/databases": {} }, answer = () => ({ rows: [] }) } = {}) {
  const listeners = [], asked = [];
  const context = vm.createContext({ console, setTimeout, clearTimeout, TextEncoder });
  const parent = {
    postMessage(message) {
      const m = plain(message);
      const reply = (result) => send({ jsonrpc: "2.0", id: m.id, result });
      if (m.method === "ui/initialize") {
        reply({ protocolVersion: "2026-01-26", hostContext: {}, hostCapabilities: { experimental } });
      } else if (m.method === "ui/notifications/initialized") {
        send({ jsonrpc: "2.0", method: "ui/notifications/tool-result", params: { structuredContent: {
          app: APP, writable: true, files: [], truncated: false,
          databases: [{ name: "readings", granted: true }, { name: "ledger", granted: false }],
        } } });
      } else if (m.method === "tools/call") {
        asked.push(m.params);
        Promise.resolve(answer(m.params.arguments)).then(
          (out) => reply({ content: [], structuredContent: out }),
          (error) => reply({ content: [], isError: true, structuredContent: error }),
        );
      }
    },
  };
  const window = { parent, addEventListener: (type, fn) => type === "message" && listeners.push(fn) };
  function send(message, source = parent) {
    setTimeout(() => listeners.forEach((fn) => fn({ source, data: message })), 0);
  }
  Object.assign(context, { window, parent, addEventListener: window.addEventListener, document: { documentElement: { dataset: {}, style: { setProperty() {} } } } });
  vm.runInContext(`(${client.trim()})({ host: "desktop", bridge: 2, limits: {} });`, context);
  context.artidir = window.artidir;
  vm.runInContext(`(${layer.trim()})();`, context);
  return { artidir: window.artidir, asked, send };
}

test("a query goes for the page's own app and resolves to the host's answer", async () => {
  const answer = { database: "readings", columns: ["city"], rows: [["Rome"]], truncated: false };
  const p = page({ answer: () => answer });
  const readings = p.artidir.database("readings");
  const params = [21];
  const out = readings.query("select city from reading where value > ?", params);
  params.push("later");
  assert.deepEqual(plain(await out), answer);
  await readings.query("select 1");
  assert.deepEqual(p.asked, [
    { name: "arti_query", arguments: { app: APP, database: "readings", sql: "select city from reading where value > ?", params: [21] } },
    { name: "arti_query", arguments: { app: APP, database: "readings", sql: "select 1", params: [] } },
  ]);
  assert.equal(await readings.granted(), true);
  assert.equal(await p.artidir.database("ledger").granted(), false);
});

test("queries run one at a time in the page's order, and one that fails holds up none", async () => {
  let running = 0, most = 0;
  const order = [];
  const p = page({ answer: async ({ sql }) => {
    most = Math.max(most, ++running);
    order.push(sql);
    await tick();
    running--;
    if (sql === "b") throw { reason: "unavailable", detail: "locked", database: "readings" };
    return { rows: [[sql]] };
  } });
  const [a, b, c] = await Promise.allSettled([
    p.artidir.database("readings").query("a"),
    p.artidir.database("readings").query("b"),
    p.artidir.database("ledger").query("c"),
  ]);
  assert.deepEqual([order, most], [["a", "b", "c"], 1]);
  assert.deepEqual([plain(a.value.rows), plain(b.reason), plain(c.value.rows)],
    [[["a"]], { reason: "unavailable", detail: "locked", database: "readings" }, [["c"]]]);
});

test("a change reaches its own database's handlers and never the app's", async () => {
  const p = page();
  await p.artidir.connect();
  const heard = [];
  p.artidir.database("readings").onChange((change) => heard.push(["changed", change.database]));
  p.artidir.database("readings").onStale((change) => heard.push(["stale", change.database]));
  p.artidir.database("ledger").onChange(() => heard.push(["ledger"]));
  p.artidir.onChange((file) => heard.push(["app", file]));
  p.artidir.onStale((file) => heard.push(["app", file]));
  const change = (kind, params, source) => p.send({ jsonrpc: "2.0", method: `notifications/artidir/${kind}`, params }, source);
  change("changed", { database: "readings" });
  change("stale", { database: "readings" });
  change("changed", { database: "readings" }, {});
  change("changed", { database: "constructor" });
  change("changed", { file: "data/notes.json", revision: null });
  await tick();
  assert.deepEqual(heard, [["changed", "readings"], ["stale", "readings"], ["app", "data/notes.json"]]);
});

test("a host that reads no database is asked nothing", async () => {
  const p = page({ experimental: { "artidir/live": {} } });
  const readings = p.artidir.database("readings");
  await assert.rejects(readings.query("select 1"), (e) => e.reason === "unsupported");
  assert.equal(await readings.granted(), false);
  assert.deepEqual(p.asked, []);
});

test("dist/artidir-database.js is current and can sit inside a script element", async () => {
  const { database } = await build();
  assert.equal(layer, database, "run `npm run build` and commit dist/");
  assert.ok(database.startsWith("(function(") && database.trim().endsWith("})"));
  assert.ok(!database.includes("</script"));
});
